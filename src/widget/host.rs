//! What the daemon does itself when a control of a built-in card is used, and
//! with which arguments.
//!
//! None of this is ever serialized. On the wire a control only says
//! `{"type": "host", "id": "hue.set"}`, with `"sends": true` if it starts a
//! turn ([`HostAction::starts_turn`]); the arguments stay here, in
//! [`Expanded::host`], under the control's name. So a client cannot choose
//! them: it names a control, and the daemon looks the control up in its own
//! expansion of the stored card.
//!
//! Every text in here is one that the card shows, and a row that the card
//! left out has no entry. A text that names something that exists (a file,
//! a room, a scene, a task to find, a section of memory) is here only if the
//! card shows it exactly as the data has it: not cut, with all its white
//! space, with nothing taken out. So for those, what was shown, what is acted
//! on and what the data says are one string. A task of a journal note is the
//! exception, see [`HostAction::JournalTick`].
//!
//! Some arguments are never shown: the ids that the data gives its rows.
//! Each says so where it is declared. Nobody has read them, so whoever
//! carries the action out has to check such an id against what it finds, or
//! hand it on as data and never as part of a request.

use std::collections::BTreeMap;

use serde_json::Value;

use super::tree::Card;

/// A card, and what the daemon does for its controls.
#[derive(Debug, Clone, PartialEq)]
pub struct Expanded {
    pub card: Card,
    /// By the name of the control. Empty for a tree that Computer wrote.
    pub host: BTreeMap<String, HostAction>,
}

/// The value a control sets (a tick, a level, a chosen option) is not in
/// here: it comes with the request, and [`super::check_values`] holds it to
/// what the card offers.
#[derive(Debug, Clone, PartialEq)]
pub enum HostAction {
    /// Sets one thing of a room's lights to what the control now holds.
    HueSet {
        /// The room's name, which is the heading over the control.
        room: String,
        /// Of the room in the card's `rooms`.
        index: usize,
        what: HueWhat,
    },
    /// Activates the scene whose name is the chosen option's value.
    HueScene {
        /// The room the scenes belong to, if the card names one.
        room: Option<String>,
    },
    /// Turns the rooms of the card off, one by one.
    HueAllOff {
        /// Every room on the card that has controls.
        rooms: Vec<String>,
    },
    /// Ticks or unticks a task of a journal note.
    ///
    /// The task is to be found by its text and by nothing less: a line that
    /// only holds the text, or differs in its letters' case, is another
    /// task. Whoever ticks has to find exactly `of` lines with this text and
    /// take the one at `nth`, or tick nothing.
    JournalTick {
        /// The note as the card names it: a path or a date, straight from the
        /// card's data and not checked in any way. `None` if it names none.
        note: Option<String>,
        /// The task as the data has it, on one line and of a length that a
        /// request may have. The title of the item is that with its white
        /// space made less, which may be the same for two tasks: this and
        /// `index` say which it is.
        text: String,
        /// Which of the tasks with this very text it is, from 0, in the
        /// order of the card's `journalTasks`.
        nth: usize,
        /// How many tasks with this very text the data has: 1, unless two
        /// lines of the note read the same.
        of: usize,
        /// Of the task in the card's `journalTasks`.
        index: usize,
    },
    /// Adds what the field holds as a task to a journal note.
    JournalAdd {
        /// As in [`HostAction::JournalTick`]: not checked in any way.
        note: Option<String>,
    },
    /// Marks a dated task (Google Tasks) as done or not, which takes a turn.
    TaskTick {
        /// The task as the title of the item has it.
        text: String,
        /// The task's id, if the card's data has one that looks like an id.
        /// Not shown, so not verified by anyone.
        id: Option<String>,
    },
    /// Writes the ticked changes to memory.
    MemoryApprove {
        /// As the card's data names it. Not checked in any way.
        target_file: String,
        /// Each with the name of the item that ticks it. Only hunks the card
        /// shows in full.
        hunks: Vec<(String, MemoryHunk)>,
        /// With the name of the item that ticks it.
        skill: Option<(String, SkillDraft)>,
    },
    /// Starts the turn that enacts a day plan.
    PlanConfirm {
        /// The plan in the spelling of the day-plan skill (`replyNudges`,
        /// `calendarBlocks`, ...), with the rows the card shows.
        ///
        /// Not shown, so not verified by anyone: the `id` of each row and
        /// the `taskRef` of a block. Each is as the data has it if it looks
        /// like an id, and the row's letter and number or `null` if not.
        plan: Value,
        /// Name of an item, and the JSON pointer into `plan` of the flag that
        /// its tick sets.
        picks: Vec<(String, String)>,
    },
    /// Starts a turn that drafts a message for one reply nudge. It sends
    /// nothing, and stays possible after the plan is confirmed.
    PlanDraft {
        /// The nudge as the item shows it. Its `id` is not shown, so not
        /// verified by anyone.
        nudge: Value,
    },
    /// Plays an album.
    SpotifyPlay {
        /// Not shown, so not verified by anyone. It has the form of
        /// Spotify's ids: 15 to 32 ASCII letters and digits.
        album_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HueWhat {
    /// On or off, from a tick.
    Power,
    /// Brightness in percent, from a slider. 0 is off.
    Level,
    /// One of [`WARMTH`], from a choice.
    Warmth,
}

/// The warmth a room can be set to: an option's value, its label, and the
/// color temperature in mirek.
pub const WARMTH: [(&str, &str, u32); 3] = [
    ("cool", "Cool", 235),
    ("neutral", "Neutral", 320),
    ("warm", "Warm", 410),
];

/// A proposed change to a memory file. `before` and `after` are what the
/// item shows as its diff, to the character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryHunk {
    /// As the data has it if it looks like an id, else `hunk-` and the row's
    /// number. Not shown, so not verified by anyone.
    pub id: String,
    /// `add`, `update`, `remove` or `prune`.
    pub kind: String,
    pub section: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDraft {
    /// What the skill is saved under: the draft's name, or its path if it
    /// has no name. It is the title of the item that ticks it.
    pub name: String,
    pub preview_markdown: String,
}

impl HostAction {
    /// What the control says on the wire.
    pub fn id(&self) -> &'static str {
        match self {
            HostAction::HueSet { .. } => "hue.set",
            HostAction::HueScene { .. } => "hue.scene",
            HostAction::HueAllOff { .. } => "hue.off",
            HostAction::JournalTick { .. } => "journal.tick",
            HostAction::JournalAdd { .. } => "journal.add",
            HostAction::TaskTick { .. } => "task.tick",
            HostAction::MemoryApprove { .. } => "memory.approve",
            HostAction::PlanConfirm { .. } => PLAN_CONFIRM,
            HostAction::PlanDraft { .. } => PLAN_DRAFT,
            HostAction::SpotifyPlay { .. } => "spotify.play",
        }
    }

    /// Whether it asks Computer, and so takes a turn. The others the daemon
    /// or the host does without one, the approval of a memory change too: it
    /// writes the file.
    pub fn starts_turn(&self) -> bool {
        match self {
            HostAction::TaskTick { .. }
            | HostAction::PlanConfirm { .. }
            | HostAction::PlanDraft { .. } => true,
            HostAction::HueSet { .. }
            | HostAction::HueScene { .. }
            | HostAction::HueAllOff { .. }
            | HostAction::JournalTick { .. }
            | HostAction::JournalAdd { .. }
            | HostAction::MemoryApprove { .. }
            | HostAction::SpotifyPlay { .. } => false,
        }
    }
}

pub(super) const PLAN_CONFIRM: &str = "plan.confirm";
pub(super) const PLAN_DRAFT: &str = "plan.draft";
