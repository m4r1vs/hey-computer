//! In a card that Computer wrote, what a button sends and where a link goes
//! stand on the card.
//!
//! Computer writes such a card itself, and a page or a mail that it read may
//! have shaped it. A button "Show the recipe" that sends "delete my notes",
//! or that opens another site, would look like any other. The person is the
//! only one who can tell, so they have to see it:
//!
//! - **Only a button acts.** `validate` takes no action on an input. What an
//!   input holds goes along with the next message, where the person reads it.
//! - **`prompt`** sends at once only if the label says what is sent ([`says`])
//!   and is short enough to be shown whole. Any other text goes into the
//!   composer first, where it is read, changed and sent, or not.
//! - **`submit`** always goes through the composer. So a form is a message
//!   like any other: it has the changes on the card in words, the daemon
//!   starts no turn for it, and it does not make the card done.
//! - **A link** has the name of its host on the button or the item.
//!
//! A known limit: the host is where a link begins. If a page there sends the
//! browser on to another site, the card cannot know it.
//!
//! All of this runs when a card is read, so it also holds for stored cards.

use url::Url;

use super::data::line;
use super::limits::{ONE_LINE_WIDTH, SEEN_HOST_CHARS, SEEN_LABEL_WIDTH, SUBTITLE_CHARS};
use super::tree::{Action, Card, Node, Tone};

pub(super) fn show(card: &mut Card) {
    card.walk_mut(&mut |node| {
        let unseen = match node.action() {
            Some(Action::Prompt { text }) => !says(node.label().unwrap_or(""), text),
            Some(Action::Submit { .. }) => true,
            _ => false,
        };
        if unseen {
            into_composer(node);
        }
        if let Some(host) = link_of(node).and_then(host_of) {
            name_host(node, &host);
        }
    });
}

/// The person sends it, not the button.
pub(super) fn into_composer(node: &mut Node) {
    let Some(action) = node.action_mut() else {
        return;
    };
    *action = match action.take() {
        Some(Action::Prompt { text } | Action::Submit { text }) => {
            Some(Action::Compose { text, hint: None })
        }
        other => other,
    };
}

/// Whether `label` says the same as `text`, but for case, white space and one
/// punctuation mark at the end. A label that a host may cut says nothing for
/// sure.
fn says(label: &str, text: &str) -> bool {
    let plain = |text: &str| {
        let text = line(text, usize::MAX).to_lowercase();
        text.strip_suffix(['.', '!', '?', ':', '…', '。', '！', '？'])
            .unwrap_or(&text)
            .trim_end()
            .to_string()
    };
    width(label) <= ONE_LINE_WIDTH && plain(label) == plain(text)
}

/// About how much room `text` takes on a line, in letters. What is not of an
/// alphabet like this one (Chinese, Japanese, Korean, emoji) counts double.
fn width(text: &str) -> usize {
    text.chars().map(width_of).sum()
}

fn width_of(ch: char) -> usize {
    match ch {
        '\0'..='\u{10FF}' | '\u{1E00}'..='\u{20CF}' => 1,
        _ => 2,
    }
}

/// The beginning of `text` that has room, with `…` if that is not all.
fn fit(text: &str, room: usize) -> String {
    if width(text) <= room {
        return text.to_string();
    }
    let mut left = room.saturating_sub(1);
    let start: String = text
        .chars()
        .take_while(|ch| {
            let fits = width_of(*ch) <= left;
            left = left.saturating_sub(width_of(*ch));
            fits
        })
        .collect();
    format!("{}…", start.trim_end())
}

fn link_of(node: &Node) -> Option<&str> {
    match node {
        Node::Item { url, .. } => url.as_deref(),
        _ => match node.action() {
            Some(Action::Url { url }) => Some(url),
            _ => None,
        },
    }
}

/// The host that a browser goes to, with the port if it is not the usual one.
/// The parser says it and not the spelling of the link. A name with letters
/// beyond ASCII comes as `xn--...` and stays so: written out, it could look
/// like that of another site.
pub(super) fn host_of(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

/// For comparing only: a person who reads `example.org` is not misled by
/// `www.example.org`, and what is shown is the whole name.
pub(super) fn without_www(host: &str) -> &str {
    host.strip_prefix("www.")
        .filter(|rest| rest.contains('.'))
        .unwrap_or(host)
}

/// The end of a host's name says whose it is, so what is too long loses its
/// beginning.
fn shown(host: &str) -> String {
    let chars = host.chars().count();
    if chars <= SEEN_HOST_CHARS {
        return host.to_string();
    }
    let end: String = host.chars().skip(chars - (SEEN_HOST_CHARS - 1)).collect();
    format!("…{end}")
}

/// Whether `text` names `host` and no other one. `room`: what is wider may be
/// cut where it is shown.
fn names(text: &str, host: &str, room: usize) -> bool {
    width(text) <= room && hosts_in(text, host) == (true, false)
}

/// Whether anything in `text` looks like the name of a host.
pub(super) fn names_any_host(text: &str) -> bool {
    hosts_in(text, "").1
}

/// Whether `text` names `host`, and whether it names another one.
fn hosts_in(text: &str, host: &str) -> (bool, bool) {
    let (mut named, mut other) = (false, false);
    let mut look = |word: &str| {
        let word = word.trim_matches(['.', '-', '_']);
        if !host.is_empty() && without_www(word) == without_www(host) {
            named = true;
        } else if let Some((_, end)) = word.rsplit_once('.') {
            let end = end.split(':').next().unwrap_or(end);
            other |= end.chars().count() > 1 && end.chars().all(char::is_alphabetic);
        }
    };
    let part = |ch: char| ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':');
    for word in text.to_lowercase().split(|ch| !part(ch)) {
        let word = word.trim_matches(':');
        // A colon stands before a port, or between two words.
        match word.split_once(':') {
            Some((_, port)) if port.bytes().all(|b| b.is_ascii_digit()) => look(word),
            _ => word.split(':').for_each(&mut look),
        }
    }
    (named, other)
}

/// `label` for a button that opens a page of `host`: with the name of the host,
/// if it does not have it.
pub(super) fn with_host(label: &str, host: &str) -> String {
    if names(label, host, SEEN_LABEL_WIDTH) {
        return label.to_string();
    }
    let shown = shown(host);
    if label.is_empty() {
        return shown;
    }
    let room = SEEN_LABEL_WIDTH - width(&shown) - 3;
    format!("{} · {shown}", fit(label, room))
}

fn name_host(node: &mut Node, host: &str) {
    match node {
        Node::Item {
            title,
            subtitle,
            meta,
            ..
        } => {
            let named = |text: &Option<String>, room| {
                text.as_deref().is_some_and(|text| names(text, host, room))
            };
            if names(title, host, usize::MAX)
                || named(subtitle, usize::MAX)
                || named(meta, ONE_LINE_WIDTH)
            {
                return;
            }
            let shown = shown(host);
            // `meta` has one line, and the end of a name is what matters.
            if meta.is_none() && width(&shown) <= ONE_LINE_WIDTH {
                *meta = Some(shown);
                return;
            }
            *subtitle = Some(match subtitle.as_deref() {
                None => shown,
                Some(text) => {
                    let room = SUBTITLE_CHARS - shown.chars().count() - 3;
                    format!("{} · {shown}", line(text, room))
                }
            });
        }
        Node::Button { label, tone, .. } => {
            *label = with_host(label, host);
            // On macOS the main button has one line and is cut at its end,
            // which is where the host stands. Any other takes more lines.
            if *tone == Tone::Accent && width(label) > ONE_LINE_WIDTH {
                *tone = Tone::Neutral;
            }
        }
        _ => {}
    }
}
