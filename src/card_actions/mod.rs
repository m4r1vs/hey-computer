//! `Request::WidgetAction`: a person used a control of a card, and the daemon
//! does what the control is for.
//!
//! The request names a control. Everything else comes from the daemon's own
//! expansion of the card as it is stored (`crate::widget`): which action it
//! is, its arguments, and every text of the turn that it may start. From the
//! client come only the values of the inputs, and `widget::check_values`
//! holds them to what the card offers.
//!
//! What is refused, and nothing is done then:
//!
//! - a card whose data is not what the person saw (`WidgetSpec::rev`): the
//!   names of controls are positions, and would mean other rows;
//! - a card that a newer one of its group in the conversation replaces, and a
//!   card that is done, except for what still works there;
//! - a card of an answer that is not finished. So no state is ever stored for
//!   a card that a `Reset` can still take back;
//! - a control that starts a turn while the conversation is answering
//!   (`Handle::ask_from_card`).
//!
//! A control is used once per `action_id`. The id is claimed before anything
//! is done and given back if nothing was, so a client that lost the reply
//! can send the same request again. If the daemon stopped in between, nobody
//! knows whether it was done, and the reply says that instead of doing it
//! again. A program that failed or ran out of time may have done it as well,
//! so such an id gets the same answer again ([`Memory`]). Whoever presses anew
//! has a new id.
//!
//! **Who asked.** A person used the control, and the turn is theirs as much
//! as a reply in that conversation would be: `Handle::ask` keeps it on the
//! API-key agent if the conversation is automated work, and it never moves
//! from there to the login. The words of the turn come from the card, so the
//! turn is one that a person asked for (`turns.asked_by_person`) only if the
//! turn that wrote the card was. The text of the card goes into the prompt as
//! data (`prompts`).
//!
//! The log and the audit log have the kind of the card, the action and the
//! outcome, never a text or a value.

mod journal;
mod prompts;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use crate::card_tools::{self, Asked, Job};
use crate::conductor::{self, AskParams, FromCard, Sink, StreamDelivery};
use crate::config::Config;
use crate::daemon::{self, CallerTrust, DaemonServices};
use crate::protocol::{
    Actor, InputSource, Reply, TurnWidget, WidgetActionOutcome as Outcome,
    WidgetActionRefusal as Refusal, WidgetSpec,
};
use crate::store::{self, SettledAction, TurnRecord, TurnStatus, WidgetActionRecord};
use crate::viewer_core::actions::{approve_distill_changes, project_slug_of_memory_path};
use crate::widget::{
    self, Action, Card, CardChange, CardState, Ctx, HostAction, InputValue, NewTask, Values,
};

/// One use of a card at a time, so that the second of two reads what the first
/// has left on the card and in the file.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How often a card is read again because the conversation went on meanwhile.
const READ_AGAIN: usize = 2;

/// An action that is not finished after this long was interrupted.
const UNDER_WAY: Duration = Duration::from_secs(60);

/// A `Request::WidgetAction`.
#[derive(Clone)]
pub(crate) struct Press {
    pub turn_id: u64,
    pub widget_id: String,
    pub rev: String,
    pub control: String,
    pub values: Values,
    pub action_id: String,
}

impl Press {
    /// What makes two requests the same one.
    fn fingerprint(&self) -> String {
        let parts = serde_json::json!([
            self.turn_id,
            self.widget_id,
            self.rev,
            self.control,
            self.values
        ]);
        Sha256::digest(parts.to_string().as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// What a control does. The arguments are the daemon's own.
#[derive(Debug, PartialEq)]
enum What {
    Host(HostAction),
    /// A form of Computer's own: this text, and what the inputs hold.
    Submit(String),
}

impl What {
    fn id(&self) -> &'static str {
        match self {
            What::Host(action) => action.id(),
            What::Submit(_) => "submit",
        }
    }
}

/// A control that can be used, on the card as it is stored.
struct Found {
    turn: TurnRecord,
    spec: WidgetSpec,
    card: Card,
    /// Of every input, held to the card.
    values: Values,
    what: What,
    /// Whether a turn was started for this before and the card can be used
    /// all the same: that turn did not get to the end, or it made this card.
    again: bool,
}

struct Refused {
    reason: Refusal,
    message: String,
    /// The card as it is now, if that helps.
    card: Option<TurnWidget>,
}

impl Refused {
    fn new(reason: Refusal, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            card: None,
        }
    }
}

fn expand(turn: &TurnRecord, spec: &WidgetSpec) -> widget::Expanded {
    widget::expand(
        &spec.kind,
        &spec.title,
        &spec.data,
        Ctx {
            state: turn
                .widget_states
                .get(&spec.id)
                .copied()
                .unwrap_or_default(),
            automated: !turn.asked_by_person,
            enacts_plan: widget::enacts_plan(turn.started_by_action.as_deref()),
        },
    )
}

/// The card as a client gets it.
fn as_sent(turn: &TurnRecord, widget_id: &str) -> Option<TurnWidget> {
    let mut turn = turn.clone();
    turn.fill_views();
    let widget = turn.widgets.into_iter().find(|w| w.id == widget_id)?;
    Some(TurnWidget {
        turn_id: turn.id,
        widget,
    })
}

/// Reads the card and finds what the control does, or why it does nothing.
fn find(state_dir: &Path, press: &Press) -> Result<std::result::Result<Found, Refused>> {
    let no_card = || Refused::new(Refusal::NotFound, "This card is not there any more.");
    let Some(turn) = store::get_turn(state_dir, press.turn_id)?.filter(|turn| !turn.hidden) else {
        return Ok(Err(no_card()));
    };
    match turn.status {
        TurnStatus::Queued | TurnStatus::Running | TurnStatus::NeedsAttention => {
            return Ok(Err(Refused::new(
                Refusal::Busy,
                "The answer with this card is not finished yet.",
            )));
        }
        TurnStatus::Completed
        | TurnStatus::Suppressed
        | TurnStatus::Failed
        | TurnStatus::Cancelled => {}
    }
    let Some(at) = turn.widgets.iter().position(|w| w.id == press.widget_id) else {
        return Ok(Err(no_card()));
    };
    let spec = turn.widgets[at].clone();
    let refuse = |reason, message: &str| {
        Ok(Err(Refused {
            card: as_sent(&turn, &spec.id),
            ..Refused::new(reason, message)
        }))
    };
    if widget::revision(&spec.kind, &spec.title, &spec.data) != press.rev {
        return refuse(
            Refusal::Changed,
            "This card has changed. Look at it again before you use it.",
        );
    }
    let widget::Expanded { card, mut host } = expand(&turn, &spec);
    if let Some(group) = &card.group {
        let newer = |turn: &TurnRecord, from: usize| {
            turn.widgets[from..]
                .iter()
                .any(|w| expand(turn, w).card.group.as_ref() == Some(group))
        };
        if newer(&turn, at + 1)
            || store::later_turns_with_cards(state_dir, turn.conversation_id, turn.id)?
                .iter()
                .any(|later| newer(later, 0))
        {
            return refuse(
                Refusal::Superseded,
                "There is a newer card for this in the conversation.",
            );
        }
    }
    let what = match card.control(&press.control).and_then(|node| node.action()) {
        Some(Action::Host { .. }) => host.remove(&press.control).map(What::Host),
        Some(Action::Submit { text }) => Some(What::Submit(text.clone())),
        // The client does these itself.
        Some(
            Action::Prompt { .. } | Action::Compose { .. } | Action::Url { .. } | Action::Unknown,
        )
        | None => None,
    };
    let Some(what) = what else {
        // A card that is done has lost what it was for.
        return if card.state == CardState::Done {
            refuse(Refusal::CardDone, "This has been done already.")
        } else {
            refuse(Refusal::UnknownControl, "This card has nothing to do here.")
        };
    };
    let values = match widget::check_values(&card, &press.values) {
        Ok(values) => values,
        Err(rejection) => return refuse(Refusal::InvalidValue, &rejection.to_string()),
    };
    // A proposal of a turn that was carrying out another plan comes after what
    // that turn had done by then.
    let again = turn.started_by_action.as_deref() == Some(what.id())
        || store::has_later_turn_of_action(state_dir, turn.conversation_id, turn.id, what.id())?;
    Ok(Ok(Found {
        again,
        turn,
        spec,
        card,
        values,
        what,
    }))
}

/// What has become of a use of a control.
enum Carried {
    Reply(Box<Reply>),
    /// It started this turn, whose replies follow.
    Turn {
        id: u64,
        rx: mpsc::UnboundedReceiver<StreamDelivery>,
        /// Whether the card changes when the turn has done it.
        settles: bool,
    },
}

/// An outcome without a turn.
struct Ended {
    outcome: Outcome,
    message: String,
    /// What the card keeps, if it was done.
    leaves: CardChange,
    /// A program was at work, and may have done it although it failed. So the
    /// same request must not do it again.
    maybe_done: bool,
}

impl Ended {
    fn not_done(outcome: Outcome, message: impl Into<String>) -> Self {
        Self {
            outcome,
            message: message.into(),
            leaves: CardChange::default(),
            maybe_done: false,
        }
    }
}

/// What the daemon remembers of the uses of cards for as long as it runs.
#[derive(Default)]
pub(crate) struct Memory {
    lights: card_tools::Lights,
    /// The `action_id` and the message of each [`Ended::maybe_done`] that
    /// failed, the oldest first. After a restart such an id counts as
    /// interrupted.
    failed: Mutex<VecDeque<(String, String)>>,
}

impl Memory {
    const FAILED: usize = 64;

    fn add_failed(&self, action_id: &str, message: &str) {
        let mut failed = self.failed.lock().expect("card memory mutex poisoned");
        if failed.len() == Self::FAILED {
            failed.pop_front();
        }
        failed.push_back((action_id.to_string(), message.to_string()));
    }

    fn failed(&self, action_id: &str) -> Option<String> {
        let failed = self.failed.lock().expect("card memory mutex poisoned");
        let (_, message) = failed.iter().find(|(id, _)| id == action_id)?;
        Some(message.clone())
    }
}

/// Serve one `Request::WidgetAction`.
pub(crate) async fn serve(
    svc: &DaemonServices,
    press: Press,
    trust: CallerTrust,
    reply_tx: mpsc::Sender<Reply>,
) -> Result<()> {
    if !trust.may_use_cards() {
        audit(svc, &trust, press.turn_id, "", "", "not_allowed").await;
        let message = "this caller may not use the controls of a card".to_string();
        return daemon::send_reply(&reply_tx, Reply::Error { message }).await;
    }
    let fine = (8..=64).contains(&press.action_id.len())
        && press
            .action_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !fine {
        let message = "`action_id` must be 8 to 64 of A-Z, a-z, 0-9, `_` and `-`".to_string();
        return daemon::send_reply(&reply_tx, Reply::Error { message }).await;
    }
    let (turn_id, widget_id, action_id) = (
        press.turn_id,
        press.widget_id.clone(),
        press.action_id.clone(),
    );
    // On a task of its own: a client that goes away must not leave an action
    // half done, or done and not remembered.
    let task = {
        let (svc, trust) = (svc.clone(), trust);
        tokio::spawn(async move { carry_out(&svc, &press, &trust).await })
    };
    let (id, mut rx, settles) = match task.await? {
        Ok(Carried::Reply(reply)) => return daemon::send_reply(&reply_tx, *reply).await,
        Ok(Carried::Turn { id, rx, settles }) => (id, rx, settles),
        Err(e) => {
            let message = format!("{e:#}");
            return daemon::send_reply(&reply_tx, Reply::Error { message }).await;
        }
    };
    if let Err(e) = daemon::send_reply(&reply_tx, Reply::Accepted { id }).await {
        tracing::debug!("the client of request {id} left before it was accepted: {e:#}");
        daemon::detach_stream_rx(&mut rx);
        return Ok(());
    }
    let card = settles.then_some(CardOfTurn {
        turn_id,
        widget_id,
        action_id,
    });
    daemon::forward_stream(svc, &reply_tx, id, &mut rx, true, card.as_ref()).await
}

/// The card that a turn was started from, for whoever forwards the replies of
/// that turn.
pub(crate) struct CardOfTurn {
    turn_id: u64,
    widget_id: String,
    action_id: String,
}

impl CardOfTurn {
    /// What to tell the client before `reply`, the next of the turn `id`.
    pub(crate) async fn result_before(
        &self,
        svc: &DaemonServices,
        id: u64,
        reply: &Reply,
    ) -> Option<Reply> {
        let Reply::Answer {
            text,
            denied,
            widgets,
            ..
        } = reply
        else {
            return None;
        };
        if !conductor::settles_its_card(text, denied, widgets) {
            return None;
        }
        // The conductor wrote it before it sent the answer.
        svc.store.flush().await;
        Some(Reply::WidgetActionResult {
            action_id: self.action_id.clone(),
            outcome: Outcome::Done,
            reason: None,
            message: String::new(),
            started_turn: Some(id),
            repeated: false,
            widgets: current(svc, self.turn_id, &self.widget_id).await,
        })
    }
}

/// The card as it is stored now, or nothing if it cannot be read.
async fn current(svc: &DaemonServices, turn_id: u64, widget_id: &str) -> Vec<TurnWidget> {
    let (state_dir, widget_id) = (svc.state_dir.clone(), widget_id.to_string());
    tokio::task::spawn_blocking(move || {
        let turn = store::get_turn(&state_dir, turn_id).ok().flatten()?;
        as_sent(&turn, &widget_id)
    })
    .await
    .ok()
    .flatten()
    .into_iter()
    .collect()
}

async fn carry_out(svc: &DaemonServices, press: &Press, trust: &CallerTrust) -> Result<Carried> {
    let result = |outcome, reason, message: String, started_turn, repeated, widgets| {
        Carried::Reply(Box::new(Reply::WidgetActionResult {
            action_id: press.action_id.clone(),
            outcome,
            reason,
            message,
            started_turn,
            repeated,
            widgets,
        }))
    };
    let fingerprint = press.fingerprint();
    // This also waits for the end of the turn with the card to be written.
    let before = svc
        .store
        .claim_widget_action(press.action_id.clone(), fingerprint.clone())
        .await?;
    if let Some(before) = before {
        let widgets = current(svc, press.turn_id, &press.widget_id).await;
        let (mut outcome, mut reason, message) = repeated(&before, &fingerprint);
        let mut message = message.to_string();
        if before.fingerprint == fingerprint
            && let Some(first) = svc.card_memory.failed(&press.action_id)
        {
            (outcome, reason, message) = (Outcome::Failed, None, first);
        }
        audit(svc, trust, press.turn_id, "", "", "repeated").await;
        let started = before.started_turn.filter(|_| outcome == Outcome::Done);
        if let Some(id) = started
            && !got_to_the_end(svc, id).await
        {
            outcome = Outcome::Failed;
            message = "The answer to this did not get to the end. Read it before you try again."
                .to_string();
        }
        return Ok(result(
            outcome,
            reason,
            message,
            started,
            reason != Some(Refusal::ActionIdReused),
            widgets,
        ));
    }

    let mut tries = 0;
    let (found, alone, kind, action) = loop {
        let alone = ONE_AT_A_TIME.lock().await;
        let seen = svc.handle.moment();
        svc.store.flush().await;
        let found = {
            let state_dir = svc.state_dir.clone();
            let press = press.clone();
            tokio::task::spawn_blocking(move || find(&state_dir, &press)).await?
        };
        let found = match found {
            Ok(Ok(found)) => found,
            Ok(Err(refused)) => {
                settle(svc, &press.action_id, SettledAction::NotDone).await;
                audit(svc, trust, press.turn_id, "", "", refused.reason.as_str()).await;
                return Ok(result(
                    Outcome::Refused,
                    Some(refused.reason),
                    refused.message,
                    None,
                    false,
                    refused.card.into_iter().collect(),
                ));
            }
            Err(e) => {
                settle(svc, &press.action_id, SettledAction::NotDone).await;
                return Err(e);
            }
        };
        let (kind, action) = (found.spec.kind.clone(), found.what.id());
        let turn = match prompts::for_action(&found, &press.control, &svc.config) {
            Ok(turn) => turn,
            Err(message) => {
                settle(svc, &press.action_id, SettledAction::NotDone).await;
                log(svc, trust, press, &kind, action, "invalid_value").await;
                let card = as_sent(&found.turn, &found.spec.id);
                return Ok(result(
                    Outcome::Refused,
                    Some(Refusal::InvalidValue),
                    message,
                    None,
                    false,
                    card.into_iter().collect(),
                ));
            }
        };
        if let Some(turn) = turn {
            let settles = turn.leaves.is_some();
            let (tx, rx) = mpsc::unbounded_channel();
            let started = svc.handle.ask_from_card(
                AskParams {
                    text: turn.text,
                    new: false,
                    profile: turn.profile,
                    restricted: false,
                    suppress_token: None,
                    attachments: Vec::new(),
                    source: InputSource::Typed,
                    // `Handle::ask` takes the conversation, the lane and the
                    // agent from here, so a card of automated work stays there.
                    reply_to: Some(found.turn.id),
                    distill: false,
                    schedule_id: None,
                    schedule_has_script: false,
                    initial_icons: Vec::new(),
                    actor: Actor::Human,
                    project: None,
                    caller: None,
                    caller_cwd: None,
                    depth: 0,
                    orchestrated_session_id: None,
                    interrupt: false,
                    thread_hop: 0,
                    origin: trust.origin_of(None),
                    sandbox_caller: false,
                    asked_by_person: trust.can_be_a_person() && found.turn.asked_by_person,
                },
                FromCard {
                    turn_id: found.turn.id,
                    widget_id: found.spec.id.clone(),
                    action,
                    leaves: turn.leaves,
                    seen,
                },
                Sink::Stream {
                    tx,
                    detach_to_present: true,
                },
            );
            return match started {
                Ok(id) => {
                    let done = SettledAction::Done {
                        started_turn: Some(id),
                    };
                    settle(svc, &press.action_id, done).await;
                    log(svc, trust, press, &kind, action, "started").await;
                    Ok(Carried::Turn { id, rx, settles })
                }
                Err(message) if message == conductor::CARD_READ_TOO_EARLY && tries < READ_AGAIN => {
                    tries += 1;
                    continue;
                }
                Err(message) => {
                    settle(svc, &press.action_id, SettledAction::NotDone).await;
                    let busy = message == conductor::CONVERSATION_BUSY
                        || message == conductor::CARD_READ_TOO_EARLY;
                    log(
                        svc,
                        trust,
                        press,
                        &kind,
                        action,
                        if busy { "busy" } else { "failed" },
                    )
                    .await;
                    Ok(result(
                        if busy {
                            Outcome::Refused
                        } else {
                            Outcome::Failed
                        },
                        busy.then_some(Refusal::Busy),
                        message,
                        None,
                        false,
                        Vec::new(),
                    ))
                }
            };
        }

        break (found, alone, kind, action);
    };
    // A lamp or a player may take seconds, and leaves nothing on the card that
    // another use has to see.
    let alone = match &found.what {
        What::Host(
            HostAction::JournalTick { .. }
            | HostAction::JournalAdd { .. }
            | HostAction::MemoryApprove { .. },
        ) => Some(alone),
        What::Host(_) | What::Submit(_) => {
            drop(alone);
            None
        }
    };
    let ended = without_a_turn(svc, trust, &found, &press.control).await;
    let mut widgets = Vec::new();
    if ended.outcome == Outcome::Done {
        let changes = ended.leaves != CardChange::default();
        if changes {
            svc.store
                .change_widget(found.turn.id, found.spec.id.clone(), ended.leaves);
        }
        settle(
            svc,
            &press.action_id,
            SettledAction::Done { started_turn: None },
        )
        .await;
        // Else what the client shows is right, and the stored card is older:
        // it does not know how the lights are now.
        if changes {
            widgets = current(svc, found.turn.id, &found.spec.id).await;
        }
    } else if ended.maybe_done {
        svc.card_memory.add_failed(&press.action_id, &ended.message);
    } else {
        settle(svc, &press.action_id, SettledAction::NotDone).await;
    }
    drop(alone);
    let outcome = match ended.outcome {
        Outcome::Done => "done",
        Outcome::Refused => "refused",
        Outcome::Unavailable => "unavailable",
        Outcome::Failed => "failed",
    };
    log(svc, trust, press, &kind, action, outcome).await;
    Ok(result(
        ended.outcome,
        (ended.outcome == Outcome::Refused).then_some(Refusal::InvalidValue),
        ended.message,
        None,
        false,
        widgets,
    ))
}

/// What was done stays done, so a write that fails here is only worth a
/// warning. A repeat then hears that nobody knows.
async fn settle(svc: &DaemonServices, action_id: &str, settled: SettledAction) {
    if let Err(e) = svc
        .store
        .settle_widget_action(action_id.to_string(), settled)
        .await
    {
        tracing::warn!("cannot remember what became of a card action: {e:#}");
    }
}

async fn log(
    svc: &DaemonServices,
    trust: &CallerTrust,
    press: &Press,
    kind: &str,
    action: &'static str,
    outcome: &'static str,
) {
    tracing::info!(
        turn_id = press.turn_id,
        kind,
        action,
        outcome,
        "card action"
    );
    audit(svc, trust, press.turn_id, kind, action, outcome).await;
}

/// What to say to a request whose `action_id` has come before.
fn repeated(
    before: &WidgetActionRecord,
    fingerprint: &str,
) -> (Outcome, Option<Refusal>, &'static str) {
    if before.fingerprint != fingerprint {
        return (
            Outcome::Refused,
            Some(Refusal::ActionIdReused),
            "This `action_id` belongs to another action.",
        );
    }
    if before.done {
        return (Outcome::Done, None, "");
    }
    let age = store::unix_timestamp_ms().saturating_sub(before.created_at_ms);
    if age < UNDER_WAY.as_millis() as i64 {
        return (
            Outcome::Refused,
            Some(Refusal::Busy),
            "This is being done already.",
        );
    }
    (
        Outcome::Failed,
        None,
        "This was interrupted, and it is not known whether it was done. Check before you try again.",
    )
}

/// Whether the turn that an action started did what it was for, as far as
/// that is known: one that still runs may yet, and one that is not in the
/// history any more says nothing against it.
async fn got_to_the_end(svc: &DaemonServices, id: u64) -> bool {
    let state_dir = svc.state_dir.clone();
    let turn = tokio::task::spawn_blocking(move || store::get_turn(&state_dir, id)).await;
    let Ok(Ok(Some(turn))) = turn else {
        return true;
    };
    match turn.status {
        TurnStatus::Queued | TurnStatus::Running | TurnStatus::NeedsAttention => true,
        TurnStatus::Failed | TurnStatus::Cancelled => false,
        TurnStatus::Completed | TurnStatus::Suppressed => {
            conductor::settles_its_card(&turn.answer, &turn.denied, &turn.widgets)
        }
    }
}

/// Whether the switch of `control` is to be on.
fn wants(values: &Values, control: &str) -> bool {
    matches!(values.get(control), Some(InputValue::Bool(true)))
}

/// The actions that Computer is not asked for.
async fn without_a_turn(
    svc: &DaemonServices,
    trust: &CallerTrust,
    found: &Found,
    control: &str,
) -> Ended {
    match &found.what {
        What::Host(
            action @ (HostAction::HueSet { .. }
            | HostAction::HueScene { .. }
            | HostAction::HueAllOff { .. }
            | HostAction::SpotifyPlay { .. }),
        ) => with_a_tool(svc, trust, found, action, control).await,
        What::Host(HostAction::JournalTick { note, index, .. }) => {
            let done = wants(&found.values, control);
            let (note, index, rows) = (
                note.clone(),
                *index,
                widget::journal_tasks(&found.spec.data),
            );
            let leaves = CardChange {
                ticks: Values::from([(control.to_string(), InputValue::Bool(done))]),
                ..CardChange::default()
            };
            on_a_file(svc, move |config| {
                let vault = &config.instructions.vault;
                let name = journal::tick(vault, note.as_deref(), &rows, index, done)?;
                let what = if done { "ticked" } else { "open again" };
                Ok((format!("Task {what} in {name}"), leaves))
            })
            .await
        }
        What::Host(HostAction::JournalAdd { note }) => {
            let text = match found.values.get(control) {
                Some(InputValue::Text(text)) if !text.trim().is_empty() => text.trim().to_string(),
                _ => return Ended::not_done(Outcome::Refused, "The task is empty."),
            };
            let (note, rows) = (note.clone(), widget::journal_tasks(&found.spec.data));
            on_a_file(svc, move |config| {
                let vault = &config.instructions.vault;
                let (name, at) = journal::add(vault, note.as_deref(), &text, &rows)?;
                let leaves = CardChange {
                    new_task: Some(NewTask { text, at }),
                    ..CardChange::default()
                };
                Ok((format!("Task added to {name}"), leaves))
            })
            .await
        }
        What::Host(HostAction::MemoryApprove {
            target_file,
            hunks,
            skill,
        }) => {
            let ticked = |name: &str| wants(&found.values, name);
            let hunks: Vec<_> = hunks
                .iter()
                .filter(|(name, _)| ticked(name))
                .map(|(_, hunk)| {
                    serde_json::json!({
                        "id": hunk.id, "kind": hunk.kind, "section": hunk.section,
                        "before": hunk.before, "after": hunk.after,
                    })
                })
                .collect();
            let skill = skill
                .as_ref()
                .filter(|(name, _)| ticked(name))
                .map(|(_, draft)| {
                    serde_json::json!({
                        "name": draft.name, "previewMarkdown": draft.preview_markdown,
                    })
                });
            if hunks.is_empty() && skill.is_none() {
                return Ended::not_done(Outcome::Refused, "None of the changes is ticked.");
            }
            let approved = serde_json::json!({
                "targetFile": target_file,
                "hunks": hunks,
                "includeSkill": skill.is_some(),
                "skillDraft": skill,
            });
            let leaves = CardChange {
                done: true,
                ticks: found.values.clone(),
                new_task: None,
            };
            let is_global = project_slug_of_memory_path(target_file).is_none();
            let with_skill = skill.is_some();
            let state_dir = svc.state_dir.clone();
            let ended = on_a_file(svc, move |config| {
                // It holds the file to the memory files of this daemon.
                let out = approve_distill_changes(
                    config,
                    Some(&state_dir),
                    config.user_skills_dir().as_deref(),
                    &approved,
                    None,
                )?;
                Ok((out.message, leaves))
            })
            .await;
            // A project's memory is read with each of its turns.
            if ended.outcome == Outcome::Done && (is_global || with_skill) {
                // It waits for running turns, and the person does not.
                let handle = svc.handle.clone();
                tokio::spawn(async move { handle.reload_memory().await });
            }
            ended
        }
        // `prompts::for_action` has a prompt for each of these.
        What::Host(
            HostAction::TaskTick { .. }
            | HostAction::PlanConfirm { .. }
            | HostAction::PlanDraft { .. },
        )
        | What::Submit(_) => Ended::not_done(Outcome::Failed, "This needs a turn."),
    }
}

/// Does `work`, which reads and writes files and says what it did and what
/// that leaves on the card.
async fn on_a_file(
    svc: &DaemonServices,
    work: impl FnOnce(&Config) -> Result<(String, CardChange)> + Send + 'static,
) -> Ended {
    let config = Arc::clone(&svc.config);
    let done = tokio::task::spawn_blocking(move || work(&config)).await;
    match done.unwrap_or_else(|e| Err(e.into())) {
        Ok((message, leaves)) => Ended {
            outcome: Outcome::Done,
            message,
            leaves,
            maybe_done: false,
        },
        // Never at `info`: it may name a task or a file.
        Err(e) => {
            tracing::debug!("a card action failed: {e:#}");
            Ended::not_done(Outcome::Failed, format!("Not done: {e:#}"))
        }
    }
}

/// Lights and music: with a program of this machine or of a workstation. The
/// card stays as it was: what the lights are is not for it to remember.
async fn with_a_tool(
    svc: &DaemonServices,
    trust: &CallerTrust,
    found: &Found,
    action: &HostAction,
    control: &str,
) -> Ended {
    let Some(job) = Job::of(action, control, &found.values) else {
        return Ended::not_done(Outcome::Failed, "This control has no value to set.");
    };
    let asked = Asked {
        turn_id: found.turn.id,
        conversation_id: found.turn.conversation_id,
        device_id: trust.device_id(),
    };
    let (lights, tools) = (&svc.card_memory.lights, &svc.config.card_tools);
    match card_tools::carry_out(&svc.nodes, lights, tools, job, &asked).await {
        card_tools::Ended::Done(message) => Ended {
            outcome: Outcome::Done,
            message,
            leaves: CardChange::default(),
            maybe_done: false,
        },
        card_tools::Ended::Unavailable(message) => Ended::not_done(Outcome::Unavailable, message),
        card_tools::Ended::Failed(message) => Ended {
            maybe_done: true,
            ..Ended::not_done(Outcome::Failed, message)
        },
    }
}

/// Metadata only (`SEC-10`): kinds, names of ours and ids.
async fn audit(
    svc: &DaemonServices,
    trust: &CallerTrust,
    turn_id: u64,
    kind: &str,
    action: &str,
    outcome: &str,
) {
    let event = store::NewAuditEvent {
        created_at: store::unix_timestamp_ms(),
        actor: trust.actor_label().to_string(),
        device_id: trust.device_id(),
        turn_id: Some(turn_id),
        event_type: "widget_action".to_string(),
        summary: format!(
            "card action {}: {outcome}",
            if action.is_empty() { "-" } else { action }
        ),
        outcome: match outcome {
            "started" | "done" | "repeated" => store::AuditOutcome::Ok,
            "failed" | "unavailable" => store::AuditOutcome::Error,
            _ => store::AuditOutcome::Denied,
        },
        meta: serde_json::json!({ "kind": kind, "action": action, "outcome": outcome }),
    };
    if let Err(e) = svc.store.append_audit_event(event).await {
        tracing::warn!("cannot write a card action to the audit log: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeat_says_what_is_known_of_the_first() {
        let now = store::unix_timestamp_ms();
        let long_ago = now - UNDER_WAY.as_millis() as i64 - 1;
        let record = |created_at_ms, done| WidgetActionRecord {
            fingerprint: "a".to_string(),
            created_at_ms,
            done,
            started_turn: None,
        };
        let cases = [
            (
                record(now, true),
                "b",
                Outcome::Refused,
                Some(Refusal::ActionIdReused),
            ),
            (record(long_ago, true), "a", Outcome::Done, None),
            (
                record(now, false),
                "a",
                Outcome::Refused,
                Some(Refusal::Busy),
            ),
            // The daemon stopped in between, so it may have been done.
            (record(long_ago, false), "a", Outcome::Failed, None),
        ];
        for (before, fingerprint, outcome, reason) in cases {
            let (said, why, _) = repeated(&before, fingerprint);
            assert_eq!((said, why), (outcome, reason), "{before:?}");
        }
    }
}
