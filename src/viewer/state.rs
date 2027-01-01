//! Pure-Rust, display-free UI state machine for the native GTK4 viewer.
//!
//! Keeps view modes, 100-entry Vim jump list,
//! smartcase Find state, per-turn runtime state (`<details>`, activity log,
//! snippet outputs, reMarkable link states), and per-card interactive state
//! (local edits, optimistic RPC locks, `Card::group` superseding, unsent
//! changes chip) strictly testable without a Wayland display.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use hey_computer::protocol::WidgetSpec;
use hey_computer::widget::tree::{Card, CardState, InputValue, Node, Portion, Values};

use super::loader::{ViewerHistoryFeed, ViewerThread};

pub const MAX_JUMP_LIST: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Thread,
    /// All conversations, with nothing open.
    List,
}

impl ViewMode {
    /// Its name in the stack of pages.
    pub fn page(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::List => "list",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JumpEntry {
    pub mode: ViewMode,
    pub turn_id: Option<u64>,
    pub scroll_y: f64,
}

#[derive(Debug, Default, Clone)]
pub struct JumpList {
    entries: Vec<JumpEntry>,
    cursor: usize,
}

impl JumpList {
    pub fn push(&mut self, entry: JumpEntry) {
        if self.cursor < self.entries.len() {
            self.entries.truncate(self.cursor);
        }
        if self.entries.last().is_some_and(|e| {
            e.mode == entry.mode
                && e.turn_id == entry.turn_id
                && (e.scroll_y - entry.scroll_y).abs() < 4.0
        }) {
            return;
        }
        self.entries.push(entry);
        if self.entries.len() > MAX_JUMP_LIST {
            self.entries.remove(0);
        }
        self.cursor = self.entries.len();
    }

    pub fn back(&mut self, current: JumpEntry) -> Option<JumpEntry> {
        if self.entries.is_empty() || self.cursor == 0 {
            return None;
        }
        if self.cursor == self.entries.len() {
            self.entries.push(current);
            if self.entries.len() > MAX_JUMP_LIST {
                self.entries.remove(0);
                self.cursor = self.cursor.saturating_sub(1);
            }
        }
        self.cursor = self.cursor.saturating_sub(1);
        self.entries.get(self.cursor).cloned()
    }

    /// Whether there is anything to go back to.
    pub fn has_past(&self) -> bool {
        !self.entries.is_empty() && self.cursor > 0
    }

    pub fn forward(&mut self) -> Option<JumpEntry> {
        if self.cursor + 1 >= self.entries.len() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor).cloned()
    }
}

#[derive(Debug, Default, Clone)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub active_index: usize,
    pub total: usize,
}

impl FindState {
    pub fn set_query(&mut self, q: String) {
        if self.query != q {
            self.query = q;
            self.active_index = 0;
        }
    }

    pub fn next(&mut self) -> Option<usize> {
        if self.total == 0 {
            return None;
        }
        self.active_index = (self.active_index + 1) % self.total;
        Some(self.active_index)
    }

    pub fn prev(&mut self) -> Option<usize> {
        if self.total == 0 {
            return None;
        }
        self.active_index = if self.active_index == 0 {
            self.total - 1
        } else {
            self.active_index - 1
        };
        Some(self.active_index)
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.active_index = 0;
        self.total = 0;
    }

    pub fn active_query(&self) -> Option<&str> {
        (self.open && !self.query.is_empty()).then_some(self.query.as_str())
    }

    pub fn status_text(&self) -> String {
        if self.query.is_empty() {
            String::new()
        } else if self.total == 0 {
            "No matches".into()
        } else {
            format!("{}/{}", self.active_index + 1, self.total)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeRunStatus {
    Running,
    Exited(i32),
    Denied,
    TimedOut,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone)]
pub struct CodeRunOutput {
    pub lang: String,
    pub status: CodeRunStatus,
    pub duration_ms: Option<u64>,
    pub stdout: String,
    pub stderr: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemarkableState {
    Idle,
    Sending,
    Sent,
    Error,
}

#[derive(Clone, Default)]
pub struct TurnRuntimeState {
    pub details_state: Rc<RefCell<HashMap<usize, bool>>>,
    /// `(has_prose_phase, user_opened)` override for `turn-activity-log`.
    pub activity_override: Option<(bool, bool)>,
    pub code_outputs: HashMap<usize, CodeRunOutput>,
    pub queued_optimistic: Vec<String>,
}

/// Interactive state for one rendered widget card `(turn_key, widget_id)`.
#[derive(Debug, Clone, Default)]
pub struct CardRuntimeState {
    pub initial: Values,
    pub values: Values,
    pub pending: bool,
    pub note: Option<(String, bool)>,
    pub selected_course_point: Option<usize>,
    pub selected_hours_row: Option<usize>,
}

impl CardRuntimeState {
    /// Seed initial input values from the card tree, preserving any existing user edits.
    pub fn seed_from_card(&mut self, card: &Card) {
        let mut defaults = BTreeMap::new();
        card.walk(&mut |node| match node {
            Node::Item {
                name: Some(name),
                checked: Some(v),
                ..
            } => {
                defaults.insert(name.clone(), InputValue::Bool(*v));
            }
            Node::Toggle { name, checked, .. } => {
                defaults.insert(name.clone(), InputValue::Bool(*checked));
            }
            Node::Slider { name, value, .. } => {
                defaults.insert(name.clone(), InputValue::Int(i64::from(*value)));
            }
            Node::Stepper { name, value, .. } => {
                defaults.insert(name.clone(), InputValue::Int(i64::from(*value)));
            }
            Node::Choice {
                name,
                value: Some(v),
                ..
            } => {
                defaults.insert(name.clone(), InputValue::Text(v.clone()));
            }
            Node::Field {
                name,
                value: Some(v),
                ..
            } => {
                defaults.insert(name.clone(), InputValue::Text(v.clone()));
            }
            _ => {}
        });
        for (k, v) in &defaults {
            self.initial.entry(k.clone()).or_insert_with(|| v.clone());
            self.values.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }

    /// Format a [`Portion`] according to the linked stepper's current value.
    pub fn format_portion(&self, card: &Card, portion: &Portion) -> Option<String> {
        let idx = if let Some(stepper_name) = portion.of.as_deref() {
            let min = card.control(stepper_name).and_then(|n| match n {
                Node::Stepper { min, .. } => Some(*min),
                _ => None,
            })?;
            let current = match self.values.get(stepper_name) {
                Some(InputValue::Int(v)) => *v as i32,
                _ => card
                    .control(stepper_name)
                    .and_then(|n| match n {
                        Node::Stepper { value, .. } => Some(*value),
                        _ => None,
                    })
                    .unwrap_or(min),
            };
            (current - min).max(0) as usize
        } else {
            0
        };
        let amt = portion
            .amounts
            .get(idx)
            .or_else(|| portion.amounts.first())?;
        let unit = portion
            .units
            .get(idx)
            .or_else(|| portion.units.first())
            .map(String::as_str)
            .unwrap_or("");
        if unit.is_empty() {
            Some(amt.clone())
        } else {
            Some(format!("{amt} {unit}"))
        }
    }

    /// Count `(ticked, all)` for a [`Node::Count`] control prefix (`of`).
    pub fn count_prefix(&self, card: &Card, prefix: &str) -> (usize, usize) {
        let mut ticked = 0usize;
        let mut total = 0usize;
        let dot_prefix = format!("{prefix}.");
        card.walk(&mut |node| {
            let (name, default_checked) = match node {
                Node::Item {
                    name: Some(name),
                    checked: Some(v),
                    ..
                } => (name.as_str(), *v),
                Node::Toggle { name, checked, .. } => (name.as_str(), *checked),
                _ => return,
            };
            if name == prefix || name.starts_with(&dot_prefix) {
                total += 1;
                let now = match self.values.get(name) {
                    Some(InputValue::Bool(b)) => *b,
                    _ => default_checked,
                };
                if now {
                    ticked += 1;
                }
            }
        });
        (ticked, total)
    }

    /// Human-readable summary lines of unsent local edits on this card (excluding
    /// controls that have their own `Host` action, which apply directly).
    pub fn unsent_change_lines(&self, card: &Card) -> Vec<String> {
        if card.state != CardState::Active {
            return Vec::new();
        }
        let mut lines = Vec::new();
        card.walk(&mut |node| {
            let Some(name) = node.name() else {
                return;
            };
            if matches!(
                node.action(),
                Some(hey_computer::widget::tree::Action::Host { .. })
            ) {
                return;
            }
            let Some(now) = self.values.get(name) else {
                return;
            };
            let initial = self.initial.get(name);
            if Some(now) == initial {
                return;
            }
            let label = node.label().unwrap_or(name);
            let formatted = match now {
                InputValue::Bool(true) => format!("{label}: checked"),
                InputValue::Bool(false) => format!("{label}: unchecked"),
                InputValue::Int(v) => match node {
                    Node::Slider { unit: Some(u), .. } => format!("{label}: {v}{u}"),
                    Node::Stepper { min, texts, .. } => {
                        let idx = (*v as i32 - *min).max(0) as usize;
                        let t = texts.get(idx).map(String::as_str).unwrap_or("");
                        if t.is_empty() {
                            format!("{label}: {v}")
                        } else {
                            format!("{label}: {t}")
                        }
                    }
                    _ => format!("{label}: {v}"),
                },
                InputValue::Text(s) => format!("{label}: {s}"),
            };
            lines.push(formatted);
        });
        lines
    }

    pub fn clear_unsent(&mut self) {
        self.values = self.initial.clone();
    }
}

/// Decode a [`WidgetSpec`]'s declarative `view` JSON into a typed [`Card`].
pub fn decode_widget_card(widget: &WidgetSpec) -> Option<Card> {
    widget
        .view
        .as_ref()
        .and_then(|v| serde_json::from_value::<Card>(v.clone()).ok())
}

/// Compute `(turn_key, widget_id)` pairs that are superseded because a newer
/// card in the same conversation shares the same non-empty `Card::group`.
pub fn superseded_card_keys(turns: &[super::loader::ViewerTurn]) -> HashSet<(String, String)> {
    let mut latest_by_group: HashMap<String, (String, String)> = HashMap::new();
    let mut all_grouped: Vec<(String, String, String)> = Vec::new();
    for turn in turns {
        for widget in &turn.widgets {
            if let Some(card) = decode_widget_card(widget)
                && let Some(group) = card.group.as_deref().filter(|g| !g.is_empty())
            {
                let key = (turn.id.clone(), widget.id.clone());
                latest_by_group.insert(group.to_string(), key.clone());
                all_grouped.push((group.to_string(), key.0, key.1));
            }
        }
    }
    let mut out = HashSet::new();
    for (group, turn_id, widget_id) in all_grouped {
        if latest_by_group
            .get(&group)
            .is_some_and(|latest| latest.0 != turn_id || latest.1 != widget_id)
        {
            out.insert((turn_id, widget_id));
        }
    }
    out
}

/// What `Escape` does. It never stops a running answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeAction {
    ResetCardDay,
    BlurInput,
    /// Takes what was typed away, or leaves the field.
    ClearListSearch,
    CloseModalOrPopover,
    /// Takes what was typed away, or closes it.
    CloseSwitcher,
    CloseFind,
    BackToConversation,
    CloseWindow,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EscapeContext {
    pub has_card_day_selected: bool,
    pub input_focused: bool,
    pub find_input_focused: bool,
    pub list_search_focused: bool,
    pub modal_or_popover_open: bool,
    pub switcher_open: bool,
    pub find_open: bool,
    /// All conversations are shown, and a conversation was open before.
    pub way_back: bool,
}

/// One layer after the other, as in `docs/VIEWER_SHORTCUTS.md`.
pub fn resolve_escape(ctx: EscapeContext) -> EscapeAction {
    // It lies over everything and has the focus
    if ctx.switcher_open {
        return EscapeAction::CloseSwitcher;
    }
    if ctx.find_input_focused {
        return EscapeAction::CloseFind;
    }
    if ctx.list_search_focused {
        return EscapeAction::ClearListSearch;
    }
    if ctx.input_focused {
        return EscapeAction::BlurInput;
    }
    if ctx.modal_or_popover_open {
        return EscapeAction::CloseModalOrPopover;
    }
    if ctx.find_open {
        return EscapeAction::CloseFind;
    }
    if ctx.has_card_day_selected {
        return EscapeAction::ResetCardDay;
    }
    if ctx.way_back {
        return EscapeAction::BackToConversation;
    }
    EscapeAction::CloseWindow
}

/// Collect all unsent card edits across the active thread for the composer `changesChip`.
pub fn collect_unsent_card_changes(
    thread: &ViewerThread,
    card_states: &HashMap<(String, String), CardRuntimeState>,
) -> Vec<(String, String)> {
    let superseded = superseded_card_keys(&thread.turns);
    let mut out = Vec::new();
    for turn in &thread.turns {
        for widget in &turn.widgets {
            let Some(card) = decode_widget_card(widget) else {
                continue;
            };
            let key = (turn.id.clone(), widget.id.clone());
            if superseded.contains(&key) {
                continue;
            }
            if let Some(st) = card_states.get(&key) {
                for line in st.unsent_change_lines(&card) {
                    out.push((card.title.clone(), line));
                }
            }
        }
    }
    out
}

/// Format unsent card changes to append to an outgoing composer prompt.
pub fn append_unsent_changes_to_prompt(prompt: &str, changes: &[(String, String)]) -> String {
    if changes.is_empty() {
        return prompt.to_string();
    }
    let mut out = prompt.to_string();
    out.push_str("\n\n[Card changes]\n");
    for (title, line) in changes {
        out.push_str(&format!("- {title}: {line}\n"));
    }
    out
}

/// Live UI state owned by the GTK4 viewer on the main thread.
pub struct ViewerUiState {
    pub view_mode: ViewMode,
    pub thread: ViewerThread,
    /// None until it was loaded once.
    pub feed: Option<ViewerHistoryFeed>,
    /// What was searched for, and what was found.
    pub search: Option<(String, ViewerHistoryFeed)>,
    pub drop_cap_enabled: bool,
    pub show_turn_info: bool,
    pub selected_profile: String,
    pub available_profiles: Vec<String>,
    pub streaming_follow: bool,
    pub is_streaming: bool,
    pub tts_playing: bool,
    pub dark_mode: bool,
    pub glass_mode: bool,
    pub find: FindState,
    pub jump_list: JumpList,
    pub turns_runtime: HashMap<String, TurnRuntimeState>,
    pub card_states: HashMap<(String, String), CardRuntimeState>,
    pub remarkable_states: HashMap<String, RemarkableState>,
    pub active_card_day_key: Option<(String, String)>,
}

impl ViewerUiState {
    pub fn turn_runtime(&mut self, turn_id: &str) -> &mut TurnRuntimeState {
        self.turns_runtime.entry(turn_id.to_string()).or_default()
    }

    pub fn clear_all_unsent_card_changes(&mut self) {
        for st in self.card_states.values_mut() {
            st.clear_unsent();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hey_computer::widget::tree::{Action, Tone};

    #[test]
    fn escape_takes_one_layer_after_the_other() {
        // Everything open at once, and then what is on top goes away
        let mut ctx = EscapeContext {
            has_card_day_selected: true,
            input_focused: true,
            find_input_focused: true,
            list_search_focused: true,
            modal_or_popover_open: true,
            switcher_open: true,
            find_open: true,
            way_back: true,
        };
        assert_eq!(resolve_escape(ctx), EscapeAction::CloseSwitcher);
        ctx.switcher_open = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::CloseFind);
        ctx.find_input_focused = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::ClearListSearch);
        ctx.list_search_focused = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::BlurInput);
        ctx.input_focused = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::CloseModalOrPopover);
        ctx.modal_or_popover_open = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::CloseFind);
        ctx.find_open = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::ResetCardDay);
        ctx.has_card_day_selected = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::BackToConversation);
        ctx.way_back = false;
        assert_eq!(resolve_escape(ctx), EscapeAction::CloseWindow);
    }

    #[test]
    fn jump_list_navigates_back_and_forward_and_caps_at_100() {
        let mut jl = JumpList::default();
        for i in 0..120 {
            jl.push(JumpEntry {
                mode: ViewMode::Thread,
                turn_id: Some(i),
                scroll_y: i as f64 * 10.0,
            });
        }
        assert_eq!(jl.entries.len(), MAX_JUMP_LIST);
        let cur = JumpEntry {
            mode: ViewMode::Thread,
            turn_id: Some(999),
            scroll_y: 0.0,
        };
        let back = jl.back(cur.clone()).expect("back");
        assert_eq!(back.turn_id, Some(119));
        let fwd = jl.forward().expect("forward");
        assert_eq!(fwd.turn_id, Some(999));
    }

    #[test]
    fn card_state_scales_portions_counts_prefixes_and_tracks_unsent_changes() {
        let card = Card {
            title: "Bread".into(),
            subtitle: None,
            group: None,
            state: CardState::Active,
            children: vec![
                Node::Stepper {
                    name: "servings".into(),
                    label: "Loaves".into(),
                    value: 1,
                    min: 1,
                    max: 3,
                    texts: vec!["1 loaf".into(), "2 loaves".into(), "3 loaves".into()],
                    children: vec![],
                },
                Node::Item {
                    title: "Flour".into(),
                    subtitle: None,
                    meta: None,
                    icon: None,
                    tone: Tone::Neutral,
                    url: None,
                    name: Some("ing.0".into()),
                    checked: Some(false),
                    portion: Some(Portion {
                        of: Some("servings".into()),
                        amounts: vec!["500".into(), "1".into(), "1.5".into()],
                        units: vec!["g".into(), "kg".into(), "kg".into()],
                    }),
                    action: None,
                    children: vec![],
                },
                Node::Item {
                    title: "Salt".into(),
                    subtitle: None,
                    meta: None,
                    icon: None,
                    tone: Tone::Neutral,
                    url: None,
                    name: Some("ing.1".into()),
                    checked: Some(true),
                    portion: None,
                    action: Some(Action::Host {
                        id: "journal.tick".into(),
                        sends: false,
                    }),
                    children: vec![],
                },
            ],
        };
        let mut st = CardRuntimeState::default();
        st.seed_from_card(&card);
        assert_eq!(st.count_prefix(&card, "ing"), (1, 2));
        st.values.insert("servings".into(), InputValue::Int(2));
        st.values.insert("ing.0".into(), InputValue::Bool(true));
        assert_eq!(st.count_prefix(&card, "ing"), (2, 2));
        if let Node::Item {
            portion: Some(p), ..
        } = &card.children[1]
        {
            assert_eq!(st.format_portion(&card, p).as_deref(), Some("1 kg"));
        }
        let changes = st.unsent_change_lines(&card);
        assert_eq!(changes, vec!["Loaves: 2 loaves", "Flour: checked"]);
    }
}
