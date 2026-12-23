//! Shows notifications by running `notify-send`, or another program given in
//! `present.notifier` that takes the same arguments.
//!
//! [`Display`] is an actor, so that everything about one conversation happens in
//! order. Each conversation has one popup while its turn runs: status updates and
//! questions replace each other in it, and the answer takes its place. The answer
//! then stays on its own, so the next turn does not cover it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};

use crate::config::Present as PresentConfig;
use crate::notify::actions::Context;
use crate::notify::{APP_NAME, Notification};
use crate::present;
use crate::protocol::{
    NodePresentationKind as Kind, NodeUrgency as Urgency, NotificationActionId as Action,
    NotificationPersistence as Persistence,
};

/// The notifier gets this long before it is given up on.
const NOTIFIER_TIMEOUT: Duration = Duration::from_secs(5);
/// Notification category of errors, for rules in the notification daemon.
pub const ERROR_CATEGORY: &str = "x-hey-computer.error";
/// Popups waiting for a click. The oldest stops waiting when there are more.
const MAX_WAITERS: usize = 32;
/// Conversations with a popup. The oldest idle one is forgotten when there are more.
const MAX_SLOTS: usize = 64;
/// Finished turns remembered, so that a late status update cannot bring one back.
const MAX_ENDED_TURNS: usize = 256;

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Least time between two status updates of one conversation.
    pub progress_interval: Duration,
    /// How long a popup waits for a click.
    pub click_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            progress_interval: Duration::from_millis(400),
            click_timeout: Duration::from_secs(2 * 60 * 60),
        }
    }
}

type ShowResult = Result<Option<u32>, String>;

/// Handle to the actor. It stops when the last handle is dropped.
#[derive(Debug, Clone)]
pub struct Display {
    queue: mpsc::UnboundedSender<(Notification, oneshot::Sender<ShowResult>)>,
}

impl Display {
    pub fn spawn(context: Context, timing: Timing) -> Self {
        let (queue, mut items) =
            mpsc::unbounded_channel::<(Notification, oneshot::Sender<ShowResult>)>();
        let (cancel, _) = watch::channel(false);
        let mut actor = Actor {
            context,
            timing,
            slots: HashMap::new(),
            touches: 0,
            ended: VecDeque::new(),
            ended_set: HashSet::new(),
            waiters: JoinSet::new(),
            waiting: VecDeque::new(),
            next_waiter: 0,
            cancel,
        };
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    item = items.recv() => {
                        let Some((notification, reply)) = item else { break };
                        let _ = reply.send(actor.show(notification).await);
                    }
                    () = sleep_until(actor.next_due()) => actor.flush_pending().await,
                }
            }
            // A click nobody makes must not hold up the shutdown.
            let _ = actor.cancel.send(true);
            actor.waiters.abort_all();
            while actor.waiters.join_next().await.is_some() {}
        });
        Self { queue }
    }

    /// Show it and return the popup's id, if there is one.
    pub async fn show(&self, notification: Notification) -> ShowResult {
        let (reply, shown) = oneshot::channel();
        self.queue
            .send((notification, reply))
            .map_err(|_| "the notification display has stopped".to_string())?;
        shown
            .await
            .map_err(|_| "the notification display has stopped".to_string())?
    }
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

/// The popup of one conversation.
#[derive(Default)]
struct Slot {
    popup: Option<u32>,
    touched: u64,
    last_sent: Option<Instant>,
    last_progress: Option<(String, String)>,
    pending: Option<(Notification, Instant)>,
    question: Option<(u64, AbortHandle)>,
}

struct Actor {
    context: Context,
    timing: Timing,
    slots: HashMap<u64, Slot>,
    touches: u64,
    ended: VecDeque<u64>,
    ended_set: HashSet<u64>,
    waiters: JoinSet<u64>,
    /// Oldest first.
    waiting: VecDeque<(u64, AbortHandle)>,
    next_waiter: u64,
    cancel: watch::Sender<bool>,
}

impl Actor {
    async fn show(&mut self, notification: Notification) -> ShowResult {
        self.reap();
        let config = &self.context.config;
        if !config.notifications {
            return Ok(None);
        }
        if config.notifier.is_empty() {
            return Err("no notifier is configured (present.notifier)".to_string());
        }
        let item = &notification.item;
        let ended = item.turn_id.is_some_and(|id| self.ended_set.contains(&id));

        if item.is_progress() {
            return if ended || !config.progress {
                Ok(None)
            } else {
                self.progress(notification).await
            };
        }
        if item.kind == Kind::Question {
            return if ended {
                Ok(None)
            } else {
                self.question(notification).await
            };
        }

        let ends_turn = item.kind == Kind::Completion
            || item.persistence == Persistence::Error
            || notification.only_replace;
        if ends_turn && let Some(turn_id) = item.turn_id {
            self.record_ended(turn_id);
        }
        // An answered question keeps the popup of its turn, which goes on.
        let turn_goes_on = notification.only_replace && item.turn_id.is_none();
        let conversation_id = item.conversation_id;
        let replaces = conversation_id.and_then(|id| self.release_slot(id));
        if notification.only_replace && replaces.is_none() {
            return Ok(None);
        }
        let shown = self.popup(notification, replaces).await?;
        if turn_goes_on && let Some(id) = conversation_id {
            self.slot(id).popup = shown.0.or(replaces);
        }
        Ok(shown.0)
    }

    async fn progress(&mut self, mut notification: Notification) -> ShowResult {
        let interval = self.timing.progress_interval;
        let Some(conversation_id) = notification.item.conversation_id else {
            return Ok(None);
        };
        let slot = self.slot(conversation_id);
        // A tool icon can arrive without a new status text.
        if notification.item.body.is_empty() {
            let waiting = slot.pending.as_ref().map(|(n, _)| &n.item.body);
            let shown = slot.last_progress.as_ref().map(|(_, body)| body);
            if let Some(body) = waiting.or(shown) {
                notification.item.body.clone_from(body);
            }
        }
        let content = (
            notification.item.title.clone(),
            notification.item.body.clone(),
        );
        // Without an id the popup cannot be replaced, and a second one would be spam.
        let irreplaceable = slot.last_sent.is_some() && slot.popup.is_none();
        if slot.last_progress.as_ref() == Some(&content) || irreplaceable {
            slot.pending = None;
            return Ok(slot.popup);
        }
        if let Some(due) = slot.last_sent.map(|last| last + interval)
            && Instant::now() < due
        {
            slot.pending = Some((notification, due));
            return Ok(slot.popup);
        }
        self.send_progress(conversation_id, notification).await
    }

    async fn send_progress(
        &mut self,
        conversation_id: u64,
        notification: Notification,
    ) -> ShowResult {
        let slot = self.slot(conversation_id);
        slot.pending = None;
        let replaces = slot.popup;
        let content = (
            notification.item.title.clone(),
            notification.item.body.clone(),
        );
        let result = self.popup(notification, replaces).await;
        let shown = result.as_ref().ok().and_then(|(id, _)| *id);
        let slot = self.slot(conversation_id);
        slot.last_sent = Some(Instant::now());
        slot.popup = shown.or(replaces);
        // Try the same text again if replacing failed.
        if shown.is_some() || replaces.is_none() {
            slot.last_progress = Some(content);
        }
        result.map(|(id, _)| id)
    }

    fn next_due(&self) -> Option<Instant> {
        self.slots
            .values()
            .filter_map(|slot| slot.pending.as_ref().map(|(_, due)| *due))
            .min()
    }

    async fn flush_pending(&mut self) {
        let now = Instant::now();
        let due: Vec<(u64, Notification)> = self
            .slots
            .iter_mut()
            .filter_map(|(&id, slot)| {
                let (notification, _) = slot.pending.take_if(|(_, due)| *due <= now)?;
                Some((id, notification))
            })
            .collect();
        for (id, notification) in due {
            if notification
                .item
                .turn_id
                .is_some_and(|turn| self.ended_set.contains(&turn))
            {
                continue;
            }
            // The notifier logged what went wrong, and nobody waits for this one.
            let _ = self.send_progress(id, notification).await;
        }
    }

    async fn question(&mut self, notification: Notification) -> ShowResult {
        let Some(conversation_id) = notification.item.conversation_id else {
            return self.popup(notification, None).await.map(|(id, _)| id);
        };
        self.stop_question(conversation_id);
        let slot = self.slot(conversation_id);
        slot.pending = None;
        let replaces = slot.popup;
        let (shown, waiter) = self.popup(notification, replaces).await?;
        let slot = self.slot(conversation_id);
        slot.last_sent = Some(Instant::now());
        slot.last_progress = None;
        slot.popup = shown.or(replaces);
        slot.question = waiter;
        Ok(shown)
    }

    /// Run the notifier, and wait for a click in the background if there are buttons.
    async fn popup(
        &mut self,
        notification: Notification,
        replaces: Option<u32>,
    ) -> Result<(Option<u32>, Option<(u64, AbortHandle)>), String> {
        let config = &self.context.config;
        let buttons = buttons(&self.context, &notification);
        if buttons.is_empty() {
            let id = run_once(config, &notification, replaces).await?;
            return Ok((id, None));
        }

        let mut cancelled = self.cancel.subscribe();
        let command = command(config, &notification, replaces, &buttons);
        let (child, stdout) = Child::spawn(command).await?;
        let mut lines = BufReader::new(stdout).lines();
        let first = tokio::time::timeout(NOTIFIER_TIMEOUT, lines.next_line())
            .await
            .map_err(|_| too_slow())?
            .map_err(|e| format!("reading from the notifier failed: {e}"))?;
        let Some(first) = first else {
            return match child.wait().await {
                Some(status) if status.success() => Ok((None, None)),
                Some(status) => Err(format!("the notifier failed ({status})")),
                None => Err("waiting for the notifier failed".to_string()),
            };
        };
        let id = first.trim().parse::<u32>().ok();
        let clicked = move |line: &str| {
            let button = buttons.iter().find(|(key, ..)| *key == line.trim());
            button.map(|&(_, action, _)| action)
        };
        // A notifier without --print-id prints the click first.
        let mut action = id.is_none().then(|| clicked(&first)).flatten();

        let context = self.context.clone();
        let deadline = tokio::time::Instant::now() + self.timing.click_timeout;
        let waiter = self.wait_in_background(async move {
            while action.is_none() {
                let line = tokio::select! {
                    line = lines.next_line() => line,
                    () = tokio::time::sleep_until(deadline) => return,
                    _ = cancelled.changed() => return,
                };
                let Ok(Some(line)) = line else { break };
                action = clicked(&line);
            }
            child.wait().await;
            if let Some(action) = action {
                context.run(notification, action).await;
            }
        });
        Ok((id, Some(waiter)))
    }

    fn wait_in_background(
        &mut self,
        wait: impl Future<Output = ()> + Send + 'static,
    ) -> (u64, AbortHandle) {
        self.reap();
        while self.waiting.len() >= MAX_WAITERS {
            if let Some((_, oldest)) = self.waiting.pop_front() {
                oldest.abort();
            }
        }
        self.next_waiter += 1;
        let number = self.next_waiter;
        let handle = self.waiters.spawn(async move {
            wait.await;
            number
        });
        self.waiting.push_back((number, handle.clone()));
        (number, handle)
    }

    fn reap(&mut self) {
        while self.waiters.try_join_next().is_some() {}
        self.waiting.retain(|(_, handle)| !handle.is_finished());
    }

    fn record_ended(&mut self, turn_id: u64) {
        if !self.ended_set.insert(turn_id) {
            return;
        }
        self.ended.push_back(turn_id);
        if self.ended.len() > MAX_ENDED_TURNS
            && let Some(oldest) = self.ended.pop_front()
        {
            self.ended_set.remove(&oldest);
        }
    }

    fn slot(&mut self, conversation_id: u64) -> &mut Slot {
        if !self.slots.contains_key(&conversation_id) && self.slots.len() >= MAX_SLOTS {
            self.forget_oldest_slot();
        }
        self.touches += 1;
        let slot = self.slots.entry(conversation_id).or_default();
        slot.touched = self.touches;
        slot
    }

    /// Prefers one without an open question or a waiting update.
    fn forget_oldest_slot(&mut self) {
        let oldest = self
            .slots
            .iter()
            .min_by_key(|(_, slot)| {
                let busy = slot.pending.is_some()
                    || slot.question.as_ref().is_some_and(|q| !q.1.is_finished());
                (busy, slot.touched)
            })
            .map(|(&id, _)| id);
        if let Some(id) = oldest {
            self.release_slot(id);
        }
    }

    /// Forget the popup of a conversation and return its id, to be replaced.
    fn release_slot(&mut self, conversation_id: u64) -> Option<u32> {
        self.stop_question(conversation_id);
        self.slots.remove(&conversation_id)?.popup
    }

    fn stop_question(&mut self, conversation_id: u64) {
        if let Some(slot) = self.slots.get_mut(&conversation_id)
            && let Some((number, handle)) = slot.question.take()
        {
            handle.abort();
            self.waiting.retain(|(n, _)| *n != number);
        }
    }
}

type Button = (&'static str, Action, String);

/// The buttons this machine can offer. A click on the notification itself opens it.
fn buttons(context: &Context, notification: &Notification) -> Vec<Button> {
    let mut buttons: Vec<Button> = Vec::new();
    for action in &notification.item.actions {
        if !context.offers(notification, action.id) {
            continue;
        }
        let key = match action.id {
            Action::Yes => "yes",
            Action::No => "no",
            Action::Details => "details",
            Action::Reply => "reply",
            Action::Copy => "copy",
            Action::Open => "open",
            Action::Edit => "edit",
            Action::Dismiss => "dismiss",
        };
        if action.id == Action::Open {
            buttons.push(("default", Action::Open, action.label.clone()));
        }
        buttons.push((key, action.id, action.label.clone()));
    }
    buttons
}

fn command(
    config: &PresentConfig,
    notification: &Notification,
    replaces: Option<u32>,
    buttons: &[Button],
) -> Command {
    let item = &notification.item;
    let program = &config.notifier[0];
    let mut command = Command::new(program);
    command
        .args(&config.notifier[1..])
        .arg(format!("--app-name={APP_NAME}"))
        .arg(match item.urgency {
            Urgency::Low => "--urgency=low",
            Urgency::Normal => "--urgency=normal",
        })
        .arg("--print-id");
    // A script in its place need not know these.
    if Path::new(program).file_name().and_then(|n| n.to_str()) == Some("notify-send") {
        command
            .arg("--hint=boolean:x-hey-computer:true")
            .arg(format!("--icon={}", notification.icon));
        let transient = match item.persistence {
            Persistence::Default => config.transient,
            Persistence::Brief => true,
            Persistence::Persistent | Persistence::Error => false,
        };
        if transient {
            command.arg("--hint=boolean:transient:true");
        }
        if item.persistence == Persistence::Error {
            command.arg(format!("--category={ERROR_CATEGORY}"));
        }
    }
    if item.expire_ms > 0 {
        command.arg(format!("--expire-time={}", item.expire_ms));
    }
    for (key, _, label) in buttons {
        command.arg(format!("--action={key}={label}"));
    }
    if let Some(id) = replaces {
        command.arg(format!("--replace-id={id}"));
    }
    command
        .arg("--")
        .arg(&item.title)
        .arg(present::to_markup(&item.body));
    command
}

fn too_slow() -> String {
    let message = format!("the notifier took longer than {NOTIFIER_TIMEOUT:?}");
    tracing::warn!("{message}");
    message
}

/// Show one popup without buttons, outside a [`Display`]. Returns its id.
pub async fn show_once(
    config: &PresentConfig,
    notification: &Notification,
    replaces: Option<u32>,
) -> ShowResult {
    if !config.notifications {
        return Ok(None);
    }
    if config.notifier.is_empty() {
        return Err("no notifier is configured (present.notifier)".to_string());
    }
    run_once(config, notification, replaces).await
}

async fn run_once(
    config: &PresentConfig,
    notification: &Notification,
    replaces: Option<u32>,
) -> ShowResult {
    let (child, stdout) = Child::spawn(command(config, notification, replaces, &[])).await?;
    let run = async {
        let first = BufReader::new(stdout).lines().next_line().await;
        (first.ok().flatten(), child.wait().await)
    };
    let (first, status) = tokio::time::timeout(NOTIFIER_TIMEOUT, run)
        .await
        .map_err(|_| too_slow())?;
    match status {
        Some(status) if status.success() => {
            Ok(first.and_then(|line| line.trim().parse::<u32>().ok()))
        }
        Some(status) => {
            tracing::warn!("the notifier failed ({status})");
            Err(format!("the notifier failed ({status})"))
        }
        None => Err("waiting for the notifier failed".to_string()),
    }
}

/// A running notifier. Dropping it kills its process group, so that a popup that
/// is no longer waited for leaves no process behind.
struct Child {
    child: Option<tokio::process::Child>,
    group: Option<i32>,
}

impl Child {
    async fn spawn(mut command: Command) -> Result<(Self, tokio::process::ChildStdout), String> {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            // Its complaints belong in the journal.
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true);
        let mut attempts = 0;
        let mut child = loop {
            match command.spawn() {
                Ok(child) => break child,
                // A script that was only just written, as the tests do.
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 20 => {
                    attempts += 1;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Err(e) => {
                    let message = format!("cannot run the notifier: {e}");
                    tracing::warn!("{message}");
                    return Err(message);
                }
            }
        };
        let group = child.id().and_then(|pid| i32::try_from(pid).ok());
        let stdout = child.stdout.take().ok_or("the notifier has no output")?;
        let child = Some(child);
        Ok((Self { child, group }, stdout))
    }

    async fn wait(mut self) -> Option<std::process::ExitStatus> {
        let status = self.child.as_mut()?.wait().await.ok();
        self.group = None;
        self.child = None;
        status
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            // SAFETY: the child was made the leader of this group and has not
            // been waited for, so the id cannot belong to anything else.
            unsafe {
                libc::kill(-group, libc::SIGKILL);
            }
        }
        if let Some(mut child) = self.child.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                let _ = child.wait().await;
            });
        }
    }
}
