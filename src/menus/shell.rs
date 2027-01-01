//! The messages of wayland-shell, and the window they go to.
//!
//! These are the shell's types once more, only what the menus use. A dependency would tie two
//! repositories together for them, and the protocol is made for it: each side skips what it does
//! not know. `testdata/protocol.jsonl` has the examples of its `PROTOCOL.md`, so a difference
//! fails a test.
//!
//! A menu writes into a queue and never waits for the window. When that is gone, writing does
//! nothing, and [`Shell::next`] returns `None`.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::lines::{self, Line};

/// A longer line ends the connection.
pub const MAX_LINE: usize = 1 << 20;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Structs whose fields are left out while they have their default.
macro_rules! messages {
    ($($(#[$meta:meta])* $name:ident { $($(#[$field:meta])* $key:ident: $type:ty,)* })*) => { $(
        $(#[$meta])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name {
            $($(#[$field])* #[serde(skip_serializing_if = "is_default")] pub $key: $type,)*
        }
    )* };
}

macro_rules! words {
    ($($(#[$meta:meta])* $name:ident { $first:ident $(, $rest:ident)* $(,)? })*) => { $(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name { #[default] $first $(, $rest)* }
    )* };
}

words! {
    Layout { List, Grid, Tiles, Buttons, Text, Prompt }
    Input { Filter, Query, Text, Secret, None }
    /// The menus keep the order of the daemon, `None`.
    Sort { Match, None }
    Accent { Primary, Secondary, Tertiary, Off }
    /// `Title` leaves out subtitle and hint, where the menus have times and states.
    Search { All, Title }
    Width { Normal, Wide }
    /// When the typed text can be picked: if no row matches, always, or first if it is a number.
    When { Nomatch, Always, Number }
    Size { Auto, Small, Large }
    /// Of a row, several at once. `Other` is only the absence of one.
    State { Other, Active, Urgent, Disabled, Busy, Quiet, Pinned }
}

/// Why the window closed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Error,
    Picked,
    Cancelled,
    Replaced,
    Locked,
    /// A word from a newer shell.
    #[default]
    #[serde(other)]
    Unsupported,
}

messages! {
    Icon {
        name: Option<String>,
        app: Option<String>,
        path: Option<PathBuf>,
        text: Option<String>,
        color: Option<String>,
    }
    Action {
        id: String,
        label: String,
        key: Option<String>,
        /// The question before it is done.
        confirm: Option<String>,
        danger: bool,
    }
    /// For typed text that is no row.
    Other {
        id: String,
        label: String,
        when: When,
        icon: Option<Icon>,
        confirm: Option<String>,
        danger: bool,
    }
    /// A block to read, above the rows.
    Body {
        caption: Option<String>,
        text: Option<String>,
        detail: Option<String>,
        icon: Option<Icon>,
        state: State,
        size: Size,
        mono: bool,
        markdown: bool,
    }
    View {
        id: String,
        parent: Option<String>,
        layout: Layout,
        columns: u8,
        lines: u8,
        width: Width,
        accent: Accent,
        input: Input,
        search: Search,
        sort: Sort,
        multi: bool,
        select: Option<String>,
        busy: bool,
        /// Replaces what is typed, also with nothing. Without it the text stays.
        query: Option<String>,
        title: Option<String>,
        text: Option<String>,
        body: Option<Body>,
        placeholder: Option<String>,
        hint: Option<String>,
        other: Option<Other>,
        status: Option<String>,
        empty: Option<String>,
        icon: Option<Icon>,
        actions: Vec<Action>,
    }
    Row {
        id: String,
        title: String,
        subtitle: Option<String>,
        hint: Option<String>,
        value: Option<String>,
        keywords: Option<String>,
        icon: Option<Icon>,
        image: Option<PathBuf>,
        state: Vec<State>,
        section: Option<String>,
        actions: Vec<Action>,
        weight: f64,
    }
    /// Only what changes of a row. An empty text or list removes something. The keywords cannot be
    /// changed: a whole row with a known id replaces it.
    Update {
        id: String,
        title: Option<String>,
        subtitle: Option<String>,
        hint: Option<String>,
        value: Option<String>,
        icon: Option<Icon>,
        image: Option<PathBuf>,
        state: Option<Vec<State>>,
        actions: Option<Vec<Action>>,
    }
    Opened {
        v: u32,
        /// What this shell can show.
        features: Vec<String>,
    }
    Pick {
        view: String,
        id: String,
        ids: Vec<String>,
        action: String,
        /// What is typed.
        query: String,
    }
    Typed { view: String, text: String, }
    Back { view: String, }
    Empty {}
}

/// Of `error` and `note`. An empty `error` takes the last one away.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Closed {
    #[serde(default)]
    pub reason: Reason,
}

/// From a menu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToShell {
    View(Box<View>),
    Row(Box<Row>),
    Rows(Vec<Row>),
    /// The page has exactly these rows, in this order.
    Set(Vec<Row>),
    Update(Box<Update>),
    Remove(Vec<String>),
    Clear(Empty),
    /// No more rows will come: `busy` ends and `empty` may be shown.
    Done(Empty),
    Error(Text),
    Note(Text),
    Close(Empty),
}

/// To a menu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FromShell {
    Opened(Opened),
    Closed(Closed),
    Pick(Pick),
    Query(Typed),
    Submit(Typed),
    Back(Back),
}

impl Icon {
    /// One of the names in the shell's `icons.json`.
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    /// A picture, drawn as it is.
    pub fn picture(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
            ..Self::default()
        }
    }
}

impl Action {
    pub fn new(id: &str, label: &str) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            ..Self::default()
        }
    }

    /// Such as `alt+x`. Not with `h j k l e y`, which move the selection.
    pub fn key(mut self, key: &str) -> Self {
        self.key = Some(key.to_string());
        self
    }

    pub fn confirm(mut self, question: &str) -> Self {
        self.confirm = Some(question.to_string());
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

impl Row {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn icon(mut self, name: &str) -> Self {
        self.icon = Some(Icon::named(name));
        self
    }

    /// An empty hint is none.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into()).filter(|hint| !hint.is_empty());
        self
    }
}

impl View {
    /// A list as all menus have it: found by title and keywords, in the order it is sent.
    pub fn list(id: impl Into<String>, placeholder: &str) -> Self {
        Self {
            id: id.into(),
            placeholder: Some(placeholder.to_string()),
            search: Search::Title,
            sort: Sort::None,
            accent: Accent::Tertiary,
            ..Self::default()
        }
    }
}

/// Writes to the window. Can be cloned into tasks.
#[derive(Clone)]
pub struct Sender {
    /// `None` is the end.
    queue: mpsc::UnboundedSender<Option<ToShell>>,
    open: Arc<AtomicBool>,
    buttons: Arc<AtomicBool>,
}

impl Sender {
    pub fn send(&self, message: ToShell) {
        if self.is_open() {
            let _ = self.queue.send(Some(message));
        }
    }

    pub fn view(&self, view: View) {
        self.send(ToShell::View(Box::new(view)));
    }

    pub fn row(&self, row: Row) {
        self.send(ToShell::Row(Box::new(row)));
    }

    pub fn set(&self, rows: Vec<Row>) {
        self.send(ToShell::Set(rows));
    }

    pub fn done(&self) {
        self.send(ToShell::Done(Empty {}));
    }

    /// Stays above the rows until something else is tried.
    pub fn error(&self, text: impl Into<String>) {
        self.send(ToShell::Error(Text { text: text.into() }));
    }

    /// Only after the daemon said that it worked.
    pub fn note(&self, text: impl Into<String>) {
        self.send(ToShell::Note(Text { text: text.into() }));
    }

    /// Closes the window. Nothing can be written after it.
    pub fn close(&self) {
        self.send(ToShell::Close(Empty {}));
        self.open.store(false, Ordering::Release);
    }

    /// Whether the shell knows [`Layout::Buttons`]. An older one would skip the whole page.
    pub fn has_buttons(&self) -> bool {
        self.buttons.load(Ordering::Acquire)
    }

    /// Whether anybody still sees what is written.
    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }
}

/// The window of this process.
pub struct Shell {
    to: Sender,
    events: mpsc::UnboundedReceiver<FromShell>,
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
}

impl std::ops::Deref for Shell {
    type Target = Sender;

    fn deref(&self) -> &Sender {
        &self.to
    }
}

impl Shell {
    /// Needs a runtime.
    pub fn new(
        input: impl AsyncBufRead + Unpin + Send + 'static,
        output: impl AsyncWrite + Unpin + Send + 'static,
    ) -> Self {
        let open = Arc::new(AtomicBool::new(true));
        let buttons = Arc::new(AtomicBool::new(false));
        let (queue, messages) = mpsc::unbounded_channel();
        let (events, received) = mpsc::unbounded_channel();
        Self {
            reader: tokio::spawn(read(input, events, open.clone(), buttons.clone())),
            writer: tokio::spawn(write(output, messages, open.clone())),
            to: Sender {
                queue,
                open,
                buttons,
            },
            events: received,
        }
    }

    /// For a task that writes while the menu waits for events.
    pub fn sender(&self) -> Sender {
        self.to.clone()
    }

    /// The next event, or `None` once the window is gone. Nothing is lost if this is dropped
    /// before it is ready, so it can stand in a `select!`.
    pub async fn next(&mut self) -> Option<FromShell> {
        match self.events.recv().await {
            Some(FromShell::Closed(_)) | None => None,
            event => event,
        }
    }

    /// Waits until everything is written, also if a task still has a [`Sender`]. The window closes
    /// at the latest when the process ends.
    pub async fn finish(self) {
        self.reader.abort();
        self.to.open.store(false, Ordering::Release);
        let _ = self.to.queue.send(None);
        let _ = self.writer.await;
    }
}

async fn read(
    mut input: impl AsyncBufRead + Unpin,
    events: mpsc::UnboundedSender<FromShell>,
    open: Arc<AtomicBool>,
    buttons: Arc<AtomicBool>,
) {
    while let Ok(line) = lines::read(&mut input, MAX_LINE).await {
        let event = match line {
            Line::Text(line) if line.trim().is_empty() => continue,
            Line::Text(line) => serde_json::from_str::<FromShell>(&line),
            Line::TooLong(_) | Line::NotUtf8 => continue,
            Line::Eof => break,
        };
        match event {
            Ok(event) => {
                if let FromShell::Opened(opened) = &event {
                    let known = opened.features.iter().any(|word| word == "buttons");
                    buttons.store(known, Ordering::Release);
                }
                let last = matches!(event, FromShell::Closed(_));
                if last {
                    open.store(false, Ordering::Release);
                }
                if events.send(event).is_err() || last {
                    break;
                }
            }
            // Never the line itself, which has what somebody typed.
            Err(error) => tracing::debug!("skipped an event: {:?}", error.classify()),
        }
    }
    open.store(false, Ordering::Release);
}

/// After an error the rest is thrown away.
async fn write(
    mut output: impl AsyncWrite + Unpin,
    mut messages: mpsc::UnboundedReceiver<Option<ToShell>>,
    open: Arc<AtomicBool>,
) {
    while let Some(Some(message)) = messages.recv().await {
        let mut line = match serde_json::to_vec(&message) {
            Ok(line) if line.len() < MAX_LINE => line,
            Ok(line) => {
                tracing::warn!(
                    "a message of {} bytes is too long for the shell",
                    line.len()
                );
                continue;
            }
            Err(error) => {
                tracing::warn!("a message could not be written: {:?}", error.classify());
                continue;
            }
        };
        line.push(b'\n');
        let written = async {
            output.write_all(&line).await?;
            output.flush().await
        };
        if written.await.is_err() {
            open.store(false, Ordering::Release);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn every_example_of_the_protocol_survives() {
        let mut names = std::collections::BTreeSet::new();
        for line in include_str!("testdata/protocol.jsonl").lines() {
            let example: Value = serde_json::from_str(line).unwrap();
            let to =
                serde_json::from_str::<ToShell>(line).map(|m| serde_json::to_value(m).unwrap());
            let from =
                serde_json::from_str::<FromShell>(line).map(|m| serde_json::to_value(m).unwrap());
            // A field or a word that is not known would be missing here.
            assert!(
                [&to, &from].into_iter().flatten().any(|m| *m == example),
                "{line}\n{to:?}\n{from:?}"
            );
            names.extend(example.as_object().unwrap().keys().cloned());
        }
        for name in
            "view row rows set update remove clear done error note close opened closed pick \
                     query submit back"
                .split_whitespace()
        {
            assert!(names.contains(name), "there is no example of `{name}`");
        }
    }

    #[test]
    fn a_newer_shell_is_understood() {
        let event = r#"{"opened":{"v":1,"features":["list","telepathy"],"mood":"good"}}"#;
        assert!(matches!(
            serde_json::from_str(event).unwrap(),
            FromShell::Opened(opened) if opened.features.len() == 2
        ));
        let event = r#"{"closed":{"reason":"bored"}}"#;
        assert_eq!(
            serde_json::from_str::<FromShell>(event).unwrap(),
            FromShell::Closed(Closed {
                reason: Reason::Unsupported
            })
        );
    }

    #[tokio::test]
    async fn events_come_until_the_window_closes() {
        let input = concat!(
            "{\"opened\":{\"v\":1}}\n",
            "\n",
            "not json\n",
            "{\"telepathy\":{}}\n",
            "{\"back\":{\"view\":\"a\"}}\n",
            "{\"closed\":{\"reason\":\"cancelled\"}}\n",
            "{\"back\":{\"view\":\"b\"}}\n",
        );
        let mut shell = Shell::new(input.as_bytes(), tokio::io::sink());
        assert!(matches!(shell.next().await, Some(FromShell::Opened(_))));
        assert!(matches!(shell.next().await, Some(FromShell::Back(_))));
        assert_eq!(shell.next().await, None);
        assert!(!shell.is_open());
        assert_eq!(shell.next().await, None);
    }

    #[tokio::test]
    async fn everything_is_written_before_the_end_and_nothing_after_it() {
        let (ours, theirs) = tokio::io::duplex(64);
        // The other end keeps its input open, as the shell does.
        let shell = Shell::new(tokio::io::BufReader::new(tokio::io::empty()), ours);
        let sender = shell.sender();
        shell.row(Row::new("a", "A"));
        shell.close();
        sender.note("too late");
        let reading = tokio::spawn(async move {
            let mut theirs = tokio::io::BufReader::new(theirs);
            let mut all = Vec::new();
            while let Line::Text(line) = lines::read(&mut theirs, MAX_LINE).await.unwrap() {
                all.push(line);
            }
            all
        });
        shell.finish().await;
        assert_eq!(
            reading.await.unwrap(),
            [r#"{"row":{"id":"a","title":"A"}}"#, r#"{"close":{}}"#]
        );
    }

    #[tokio::test]
    async fn a_window_that_went_away_is_no_error() {
        let (ours, theirs) = tokio::io::duplex(64);
        drop(theirs);
        let shell = Shell::new(tokio::io::BufReader::new(tokio::io::empty()), ours);
        shell.note("nobody reads this");
        shell.finish().await;
    }
}
