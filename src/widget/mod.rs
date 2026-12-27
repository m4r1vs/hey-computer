//! Cards: a tree of elements that says what a card means, which each host
//! draws with its own controls.
//!
//! What is stored for a card stays what Computer gave: a kind, a title and
//! data. [`expand`] makes the tree from that on every read and nothing stores
//! the tree, so that a change here reaches the cards that exist already. The
//! tree goes out as `WidgetSpec::view`: made when a turn shows the card
//! (`conductor`), and for a stored one by whoever reads the database for a
//! client (`store::TurnRecord::fill_views`).
//! A card of the kind [`AUTHORED_KIND`] is a tree that Computer wrote itself,
//! checked by [`validate`] when it is written. The other kinds are built in:
//! their trees are made in `kinds`.
//!
//! What holds here, and what the code around this module relies on:
//!
//! - **`expand` is pure and total.** It reads no clock, no file and no
//!   configuration, so the same stored card always gives the same tree, on
//!   every machine. It gives a card for any input: data that is missing, of
//!   the wrong type or far too much reads as empty or is cut, never refused.
//! - **A card never does more than it shows.** What a control does comes from
//!   the same strings that the card shows. A row that a limit leaves out is
//!   in no action, and what is not shown whole (a memory hunk that the card
//!   has no room for) can be read but not acted on.
//! - **A name is acted on as the data has it, or not at all.** What names
//!   something that exists (a file, a room, a scene, a task to find, a
//!   section of memory) is in an action only if the card shows exactly that:
//!   not cut, with its white space as it is, with nothing taken out.
//! - **What nobody would see reaches no host and no action**: control
//!   characters, controls of writing direction, characters without a width,
//!   tag characters (`data::scan` says which, and what of them is writing).
//!   Computer may not write them, in the data of a built-in kind they are
//!   taken out before anything is shown, and a change to memory that holds
//!   one is shown with it written out and cannot be approved.
//! - **The arguments of a host action never leave the daemon.** The tree only
//!   says `{"type": "host", "id": "..."}`, and `"sends": true` if the action
//!   starts a turn. [`Expanded::host`] has the rest,
//!   under the control's name, and is never serialized. A control has that
//!   marker if, and only if, the table has its name.
//! - **A tree that Computer wrote has no host action**, whatever it says:
//!   [`validate`] refuses it, and the table of such a card is empty.
//! - **Names** are unique in a card and positional: `task.3` is the fourth of
//!   the data's tasks, also when an earlier one is not shown. So a name means
//!   the same control for as long as the stored data is the same. A request
//!   says which data it was made for ([`revision`]), and `card_actions`
//!   refuses one that was made for other data.
//! - **Done.** In a card that is done, inputs are read-only and carry no
//!   action, and a button works if, and only if, it still has one. `expand`
//!   takes away what no longer applies (confirming, approving, submitting)
//!   and leaves what sends nothing by itself: a link, a prompt, a text for
//!   the composer, the draft of a message.
//! - **Automated turns.** Content that nobody asked for may have shaped such
//!   a card, so its `prompt` and its `submit` become `compose`: the text goes
//!   into the composer and the person sends it, or not. What the inputs hold
//!   does not go along. Host actions stay as they are, since their arguments
//!   are not free text that is carried out.
//!
//! `expand` knows nothing about a card being superseded by a newer one of its
//! [`Card::group`]. The hosts lock such a card, and whoever carries an action
//! out has to refuse it.

mod change;
mod data;
pub mod gallery;
mod host;
pub mod ids;
mod kinds;
pub mod limits;
mod revision;
mod tree;
mod validate;
mod values;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use serde_json::Value;

pub use change::{CardChange, NewTask, change_data};
pub(crate) use data::is_note;
pub use host::{Expanded, HostAction, HueWhat, MemoryHunk, SkillDraft, WARMTH};
pub use kinds::tasks_journal::{JournalTask, journal_tasks};
pub use revision::revision;
pub use tree::{
    Action, Aspect, Card, CardState, DiffLine, DiffOp, Icon, InputValue, Node, Run, TextRole,
    Token, Tone, Values,
};
pub use validate::{Problem, Rejection, validate};
pub use values::{
    check_values, count_text, count_texts, disabled_controls, initial_values, visible_texts,
};

/// The kind of a card whose tree Computer wrote.
pub const AUTHORED_KIND: &str = "card";

/// The kinds whose trees are made here.
pub const BUILT_IN_KINDS: [&str; 8] = [
    "calendar_agenda",
    "transit_board",
    "tasks_journal",
    "dev_triage",
    "hue_rooms",
    "distill_diff",
    "day_plan",
    "album_of_the_day",
];

/// What `expand` is told besides the stored card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ctx {
    /// As it is stored for the card. A kind can also read from its data that
    /// the card is done (a day plan that says it was activated).
    pub state: CardState,
    /// Whether the turn that made the card was not asked for by a person
    /// there and then: a schedule, a distillation. A turn whose origin is
    /// not known counts as automated.
    pub automated: bool,
    /// Whether the turn that shows the card was started by confirming a day
    /// plan ([`enacts_plan`]). A plan it shows as activated reports on that
    /// one and does not take its place: it is in no group and cannot be
    /// confirmed. So if the turn did not get to the end, the card that was
    /// confirmed is still the one to confirm, on every host. Any other plan it
    /// shows is a new proposal, say after a message that came meanwhile.
    pub enacts_plan: bool,
}

/// Whether `started_by_action` of a turn says that it enacts a day plan.
pub fn enacts_plan(started_by_action: Option<&str>) -> bool {
    started_by_action == Some(host::PLAN_CONFIRM)
}

/// The tree of a stored card, and what the daemon does for its controls.
pub fn expand(kind: &str, title: &str, data: &Value, ctx: Ctx) -> Expanded {
    let (mut card, mut host) = if kind == AUTHORED_KIND {
        (authored(title, data, ctx.state), BTreeMap::new())
    } else if let Some((mut card, host)) = kinds::build(kind, data, ctx.state) {
        let reports = || kinds::day_plan::is_activated(data::Obj::of(data));
        if ctx.enacts_plan && kind == "day_plan" && reports() {
            card.group = None;
        }
        (card, host)
    } else {
        // `custom_html` and `skill_template_draft` were kinds once, and their
        // cards are still stored.
        (
            plain(
                ctx.state,
                "This kind of card is no longer supported.".to_string(),
            ),
            BTreeMap::new(),
        )
    };
    card.title = data::line(title, limits::TITLE_CHARS);
    if card.title.is_empty() {
        card.title = default_title(kind).to_string();
    }
    finish(&mut card, &mut host, ctx.automated);
    Expanded { card, host }
}

fn default_title(kind: &str) -> &'static str {
    match kind {
        "calendar_agenda" => "Agenda",
        "transit_board" => "Departures",
        "tasks_journal" => "Tasks",
        "dev_triage" => "Dev Triage",
        "hue_rooms" => "Lights",
        "distill_diff" => "Memory Changes",
        "day_plan" => "Day Plan",
        "album_of_the_day" => "Album of the Day",
        _ => "Card",
    }
}

fn plain(state: CardState, text: String) -> Card {
    Card {
        title: String::new(),
        subtitle: None,
        group: None,
        state,
        children: vec![Node::Text {
            text,
            role: TextRole::Note,
            tone: Tone::Neutral,
        }],
    }
}

/// A tree that Computer wrote, with its code colored.
fn authored(title: &str, data: &Value, state: CardState) -> Card {
    // It was checked when it was written. It can still fail here: the limits
    // may have been wider then.
    let Ok(mut card) = validate(
        if title.trim().is_empty() {
            "Card"
        } else {
            title
        },
        data,
    ) else {
        return plain(state, "This card can no longer be shown.".to_string());
    };
    card.state = state;
    let mut paint = kinds::Paint::new();
    card.walk_mut(&mut |node| match node {
        Node::Code { lang, text, lines } => {
            *lines = paint.lines(text, lang.as_deref().unwrap_or(""));
            text.clear();
        }
        Node::Diff {
            lang,
            before,
            after,
            lines,
        } => {
            let lang = lang.as_deref().unwrap_or("");
            for (op, side) in [(DiffOp::Del, &*before), (DiffOp::Add, &*after)] {
                if !side.is_empty() {
                    lines.extend(
                        paint
                            .lines(side, lang)
                            .into_iter()
                            .map(|runs| DiffLine { op, runs }),
                    );
                }
            }
            before.clear();
            after.clear();
        }
        _ => {}
    });
    card
}

/// The two rules that hold for every card, whatever made it.
fn finish(card: &mut Card, host: &mut BTreeMap<String, HostAction>, automated: bool) {
    let done = card.state == CardState::Done;
    card.walk_mut(&mut |node| {
        let button = matches!(node, Node::Button { .. });
        let name = node.name().map(str::to_string);
        let Some(action) = node.action_mut() else {
            return;
        };
        if done {
            let stays = button
                && match action {
                    Some(Action::Prompt { .. } | Action::Compose { .. } | Action::Url { .. }) => {
                        true
                    }
                    Some(Action::Host { id, .. }) => id == host::PLAN_DRAFT,
                    Some(Action::Submit { .. } | Action::Unknown) | None => false,
                };
            if !stays {
                *action = None;
                if let Some(name) = &name {
                    host.remove(name);
                }
            }
        }
        if automated && let Some(Action::Prompt { text } | Action::Submit { text }) = action {
            *action = Some(Action::Compose {
                text: std::mem::take(text),
                hint: None,
            });
        }
    });
}
