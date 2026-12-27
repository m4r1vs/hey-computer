//! `B2-1` Active-Host Smart Routing: decides which device gets a notification.
//! What it says is up to [`crate::notify::compose`].
//!
//! Wraps a local [`Presenter`] and a live [`NodeRegistry`]:
//! - A daemon on a desktop of its own shows everything there while no host node
//!   is connected. A server has no desktop, so nothing goes to its local
//!   presenter but speech.
//! - Status, fast and spoken answers, and failures go to the device that asked.
//! - Everything else goes to the most active unlocked desktop.
//! - If no desktop shows it, it waits in a bounded queue in memory until one
//!   can. Restarting the server empties the queue.
//!
//! Desktops are served by one task, in order. A dismissal must not overtake the
//! question it takes down, which would then stay on the screen. Everything but
//! status and dismissals is confirmed by the node ([`NodeRpc::Present`]), so a
//! desktop that cannot show it does not swallow it.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::config::ToolIcons;
use crate::notify::compose::{self, Target};
use crate::present::{Presentation, Presenter, Urgency};
use crate::protocol::{
    FailReason, HostSummary, NodeErrorCode, NodePresentation, NodeRpc, NodeRpcResult, PushEvent,
};
use crate::server::nodes::NodeRegistry;
use crate::store;

/// Notifications waiting for a desktop. The oldest goes when there are more.
pub const MAX_OFFLINE_QUEUE_LEN: usize = 64;
/// Older than this, a notification is no longer worth showing.
const OFFLINE_TTL_MS: i64 = 24 * 3_600_000;
/// A node gives its notifier 5 seconds.
const PRESENT_TIMEOUT: Duration = Duration::from_secs(8);
/// Maximum cached `(turn_id / conversation_id) -> origin_device_id` mappings.
const MAX_ORIGIN_ENTRIES: usize = 256;
#[derive(Default)]
struct OriginMap {
    by_turn: HashMap<u64, Option<String>>,
    turn_order: VecDeque<u64>,
    by_conv: HashMap<u64, Option<String>>,
    conv_order: VecDeque<u64>,
}

impl OriginMap {
    fn record(&mut self, conversation_id: u64, turn_id: u64, origin_device_id: Option<String>) {
        if self
            .by_turn
            .insert(turn_id, origin_device_id.clone())
            .is_none()
        {
            self.turn_order.push_back(turn_id);
            while self.turn_order.len() > MAX_ORIGIN_ENTRIES {
                if let Some(old) = self.turn_order.pop_front() {
                    self.by_turn.remove(&old);
                }
            }
        }
        if self
            .by_conv
            .insert(conversation_id, origin_device_id)
            .is_none()
        {
            self.conv_order.push_back(conversation_id);
            while self.conv_order.len() > MAX_ORIGIN_ENTRIES {
                if let Some(old) = self.conv_order.pop_front() {
                    self.by_conv.remove(&old);
                }
            }
        }
    }

    fn lookup(&self, conversation_id: Option<u64>, turn_id: Option<u64>) -> Option<Option<String>> {
        if let Some(tid) = turn_id
            && let Some(origin) = self.by_turn.get(&tid)
        {
            return Some(origin.clone());
        }
        if let Some(cid) = conversation_id
            && let Some(origin) = self.by_conv.get(&cid)
        {
            return Some(origin.clone());
        }
        None
    }
}

/// What the router has to know about the machine it runs on.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub tool_icons: ToolIcons,
    /// Whether the local presenter reaches a person. Not so on a server.
    pub has_own_desktop: bool,
}

/// Smart-routing [`Presenter`] implementing `B2-1`, see the module header.
pub struct MultiHostPresenter {
    local: Arc<dyn Presenter>,
    nodes: Arc<NodeRegistry>,
    options: Options,
    origins: Mutex<OriginMap>,
    desktops: mpsc::UnboundedSender<Job>,
    waiting: Waiting,
}

impl MultiHostPresenter {
    /// Must be called inside a tokio runtime, for the task that serves the desktops.
    pub fn new(local: Arc<dyn Presenter>, nodes: Arc<NodeRegistry>, options: Options) -> Self {
        let (desktops, jobs) = mpsc::unbounded_channel();
        let waiting = Waiting::default();
        let delivery = Delivery {
            nodes: Arc::clone(&nodes),
            tool_icons: options.tool_icons.clone(),
            waiting: Arc::clone(&waiting),
        };
        tokio::spawn(delivery.run(jobs));
        Self {
            local,
            nodes,
            options,
            origins: Mutex::new(OriginMap::default()),
            desktops,
            waiting,
        }
    }

    /// Number of notifications waiting for a desktop.
    pub fn offline_queue_len(&self) -> usize {
        self.waiting
            .lock()
            .expect("offline queue mutex poisoned")
            .len()
    }

    fn origin_for(&self, conversation_id: Option<u64>, turn_id: Option<u64>) -> Option<String> {
        self.origins
            .lock()
            .expect("origin map mutex poisoned")
            .lookup(conversation_id, turn_id)
            .flatten()
    }

    fn queue(&self, job: Job) {
        if self.desktops.send(job).is_err() {
            tracing::warn!("the notification delivery task has stopped");
        }
    }

    /// `None` for an event that shows nothing on a phone.
    fn for_phone(event: &Presentation) -> Option<PushEvent> {
        let item = compose::compose(event, Target::Phone)?.item;
        Some(PushEvent::Present {
            event_id: Uuid::new_v4().to_string(),
            conversation_id: item.conversation_id,
            turn_id: item.turn_id,
            item,
        })
    }

    /// Notify everywhere but on the phone that asked: on the desktop of this
    /// daemon if that is the only one, else on a host node.
    fn to_a_desktop(&self, event: Presentation, origin: Option<String>, prefer_origin: bool) {
        if self.options.has_own_desktop && origin.is_none() && self.nodes.list_hosts().is_empty() {
            self.local.present(event);
            return;
        }
        self.queue(Job::Present {
            event: Box::new(event),
            prefer: origin.filter(|_| prefer_origin),
        });
    }

    fn dismiss(&self, conversation_id: u64, turn_id: Option<u64>, reason: &'static str) {
        if let Some(device) = self.origin_for(Some(conversation_id), turn_id)
            && self.nodes.is_known_mobile(&device)
        {
            self.nodes
                .dismiss_on_mobile(&device, conversation_id, turn_id, reason);
        }
        self.queue(Job::Dismiss {
            conversation_id,
            turn_id,
            reason,
        });
    }
}

impl Presenter for MultiHostPresenter {
    fn record_turn_origin(
        &self,
        conversation_id: u64,
        turn_id: u64,
        origin_device_id: Option<String>,
    ) {
        self.origins
            .lock()
            .expect("origin map mutex poisoned")
            .record(conversation_id, turn_id, origin_device_id.clone());
        self.local
            .record_turn_origin(conversation_id, turn_id, origin_device_id);
    }

    fn present(&self, event: Presentation) {
        let (conversation_id, turn_id) = ids(&event);
        match &event {
            Presentation::SpeechStart { .. }
            | Presentation::SpeechChunk { .. }
            | Presentation::SpeechFinish { .. } => self.local.present(event),
            Presentation::DismissThreadQuestion { conversation_id } => {
                self.dismiss(*conversation_id, None, "answered");
                self.local.present(event);
            }
            Presentation::ThreadSilentComplete {
                conversation_id,
                turn_id,
            } => {
                self.dismiss(*conversation_id, Some(*turn_id), "silent_complete");
                self.local.present(event);
            }
            // Whoever cancelled it knows. Only what is still up has to go.
            Presentation::Failure {
                conversation_id,
                turn_id,
                reason: FailReason::Cancelled,
                ..
            } => {
                self.dismiss(*conversation_id, Some(*turn_id), "cancelled");
                self.local.present(event);
            }
            Presentation::ThreadStatus { .. } => {
                match self.origin_for(conversation_id, turn_id) {
                    // If that device is offline, status is of no use to another.
                    Some(device) => self.queue(Job::Status {
                        event: Box::new(event),
                        device,
                    }),
                    None if self.options.has_own_desktop => self.local.present(event),
                    None => {}
                }
            }
            Presentation::ThreadComplete {
                elapsed,
                is_voice,
                fast_return_secs,
                schedule,
                request,
                ..
            } => {
                let origin = self.origin_for(conversation_id, turn_id);
                // A self-chat message comes from the phone, but through a messenger,
                // so there is no origin device to answer.
                if schedule.is_some() || crate::messenger::is_self_chat_request(request) {
                    if let Some(push) = Self::for_phone(&event) {
                        self.nodes.deliver_schedule_to_mobile(push);
                    }
                } else if self.to_the_phone_that_asked(&event, origin.as_deref()) {
                    return;
                }
                // Zero turns this off, for briefs and detached requests.
                let still_there = *fast_return_secs > 0.0
                    && (*is_voice || elapsed.as_secs_f64() <= *fast_return_secs);
                self.to_a_desktop(event, origin, still_there);
            }
            Presentation::ThreadQuestion { .. } => {
                let origin = self.origin_for(conversation_id, turn_id);
                if !self.to_the_phone_that_asked(&event, origin.as_deref()) {
                    self.to_a_desktop(event, origin, false);
                }
            }
            Presentation::Failure { .. } => {
                let origin = self.origin_for(conversation_id, turn_id);
                if !self.to_the_phone_that_asked(&event, origin.as_deref()) {
                    self.to_a_desktop(event, origin, true);
                }
            }
            Presentation::DraftReady { .. } => {
                let origin = self.origin_for(None, turn_id);
                self.to_a_desktop(event, origin, false);
            }
            Presentation::ScheduleNotice { .. } => {
                if let Some(push) = Self::for_phone(&event) {
                    self.nodes.deliver_schedule_to_mobile(push);
                }
                self.to_a_desktop(event, None, false);
            }
            Presentation::Notice { .. } | Presentation::Error { .. } => {
                self.to_a_desktop(event, None, false);
            }
        }
    }

    fn stop_speech(&self, id: Option<u64>) -> Option<u64> {
        self.local.stop_speech(id)
    }

    fn set_speak_enabled(&self, enabled: bool) {
        self.local.set_speak_enabled(enabled);
    }

    fn speak_status(&self) -> (bool, bool) {
        self.local.speak_status()
    }

    fn active_speech_turn_id(&self) -> Option<u64> {
        self.local.active_speech_turn_id()
    }

    fn read_aloud(
        &self,
        text: String,
    ) -> std::result::Result<(u64, oneshot::Receiver<()>), String> {
        self.local.read_aloud(text)
    }
}

impl MultiHostPresenter {
    /// Returns whether a phone asked, in which case it is the only one to know.
    fn to_the_phone_that_asked(&self, event: &Presentation, origin: Option<&str>) -> bool {
        let Some(device) = origin.filter(|id| self.nodes.is_known_mobile(id)) else {
            return false;
        };
        if let Some(push) = Self::for_phone(event) {
            self.nodes.deliver_to_mobile(device, push);
        }
        true
    }
}

/// The conversation and turn an event belongs to.
fn ids(event: &Presentation) -> (Option<u64>, Option<u64>) {
    match event {
        Presentation::ThreadStatus {
            conversation_id,
            turn_id,
            ..
        }
        | Presentation::ThreadQuestion {
            conversation_id,
            turn_id,
            ..
        }
        | Presentation::ThreadSilentComplete {
            conversation_id,
            turn_id,
        }
        | Presentation::ThreadComplete {
            conversation_id,
            turn_id,
            ..
        }
        | Presentation::Failure {
            conversation_id,
            turn_id,
            ..
        } => (Some(*conversation_id), Some(*turn_id)),
        Presentation::DismissThreadQuestion { conversation_id } => (Some(*conversation_id), None),
        Presentation::DraftReady { turn_id, .. } => (None, *turn_id),
        Presentation::ScheduleNotice { .. }
        | Presentation::SpeechStart { .. }
        | Presentation::SpeechChunk { .. }
        | Presentation::SpeechFinish { .. }
        | Presentation::Notice { .. }
        | Presentation::Error { .. } => (None, None),
    }
}

/// Whether only the newer of two waiting events still matters: of one
/// conversation, or of one schedule, which could otherwise fill the queue alone.
fn outdates(new: &Presentation, old: &Presentation) -> bool {
    match (new, old) {
        (
            Presentation::ScheduleNotice { name: new, .. },
            Presentation::ScheduleNotice { name: old, .. },
        ) => new == old,
        _ => ids(new).0.is_some() && ids(new).0 == ids(old).0,
    }
}

/// Work for the task that serves the desktops.
enum Job {
    Present {
        event: Box<Presentation>,
        /// The device that asked, if it should get this before the active desktop.
        prefer: Option<String>,
    },
    Status {
        event: Box<Presentation>,
        device: String,
    },
    Dismiss {
        conversation_id: u64,
        turn_id: Option<u64>,
        reason: &'static str,
    },
    #[cfg(test)]
    Settled(oneshot::Sender<()>),
}

/// An event no desktop could show yet. Composed only when one can, because the
/// result depends on the desktop.
struct Queued {
    event: Box<Presentation>,
    created_at_ms: i64,
}

type Waiting = Arc<Mutex<VecDeque<Queued>>>;

struct Delivery {
    nodes: Arc<NodeRegistry>,
    tool_icons: ToolIcons,
    waiting: Waiting,
}

impl Delivery {
    async fn run(self, mut jobs: mpsc::UnboundedReceiver<Job>) {
        loop {
            tokio::select! {
                biased;
                job = jobs.recv() => match job {
                    Some(job) => self.work(job).await,
                    None => return,
                },
                () = self.nodes.desktop_ready() => self.catch_up().await,
            }
        }
    }

    async fn work(&self, job: Job) {
        match job {
            Job::Present { event, prefer } => {
                if !self.present(&event, prefer).await {
                    self.wait_for_a_desktop(event);
                }
            }
            Job::Status { event, device } => {
                let platform = self.nodes.resolve_host(&device).map(|host| host.platform);
                if let Ok(platform) = platform
                    && let Some(item) = self.compose(&event, &platform)
                {
                    let push = PushEvent::Present {
                        event_id: Uuid::new_v4().to_string(),
                        conversation_id: item.conversation_id,
                        turn_id: item.turn_id,
                        item,
                    };
                    self.nodes.push_event(&device, push);
                }
            }
            Job::Dismiss {
                conversation_id,
                turn_id,
                reason,
            } => {
                self.queued().retain(|queued| {
                    let (conversation, turn) = ids(&queued.event);
                    conversation != Some(conversation_id) || (turn_id.is_some() && turn != turn_id)
                });
                self.nodes
                    .broadcast_dismiss(conversation_id, turn_id, reason, None);
            }
            #[cfg(test)]
            Job::Settled(done) => {
                let _ = done.send(());
            }
        }
    }

    fn compose(&self, event: &Presentation, platform: &str) -> Option<NodePresentation> {
        let target = Target::for_platform(platform, &self.tool_icons);
        compose::compose(event, target).map(|notification| notification.item)
    }

    /// Try the desktops one after the other. Returns whether one showed it. Only
    /// the one that asked reads it aloud: whoever spoke to it may be nowhere near
    /// another one, or may have gone long ago.
    async fn present(&self, event: &Presentation, prefer: Option<String>) -> bool {
        let mut tried: Vec<String> = Vec::new();
        let mut next: Option<HostSummary> = prefer
            .as_deref()
            .and_then(|device| self.nodes.resolve_host(device).ok());
        loop {
            let Some(host) = next
                .take()
                .or_else(|| self.nodes.active_unlocked_desktop(&tried))
            else {
                return false;
            };
            let Some(mut item) = self.compose(event, &host.platform) else {
                return true;
            };
            item.speak &= prefer.as_ref() == Some(&host.device_id);
            let rpc = NodeRpc::Present { item };
            let call = self
                .nodes
                .call_rpc(&host.device_id, rpc, None, PRESENT_TIMEOUT);
            // The timeout of the call starts only once the frame is sent, which a
            // stalled connection can hold up.
            let result = tokio::time::timeout(2 * PRESENT_TIMEOUT, call).await;
            let error = match result.unwrap_or(Err(NodeErrorCode::Timeout)) {
                Ok(NodeRpcResult::Ok) => return true,
                Ok(NodeRpcResult::Error { code, .. }) | Err(code) => Some(code),
                Ok(_) => None,
            };
            tracing::warn!(device_id = %host.device_id, ?error, "a desktop did not show a notification");
            tried.push(host.device_id);
        }
    }

    fn queued(&self) -> std::sync::MutexGuard<'_, VecDeque<Queued>> {
        self.waiting.lock().expect("offline queue mutex poisoned")
    }

    fn wait_for_a_desktop(&self, event: Box<Presentation>) {
        if let Presentation::Notice {
            urgency: Urgency::Low,
            ..
        } = *event
        {
            return;
        }
        let (conversation_id, turn_id) = ids(&event);
        let mut queue = self.queued();
        queue.retain(|queued| !outdates(&event, &queued.event));
        let dropped_oldest = queue.len() >= MAX_OFFLINE_QUEUE_LEN;
        if dropped_oldest {
            queue.pop_front();
        }
        queue.push_back(Queued {
            event,
            created_at_ms: store::unix_timestamp_ms(),
        });
        tracing::info!(
            conversation_id,
            turn_id,
            queue_len = queue.len(),
            dropped_oldest,
            "a notification waits for a desktop"
        );
    }

    /// A desktop can show notifications again: deliver what is still worth it.
    /// What waits stays in the queue until a desktop has shown it. Only this
    /// task changes the queue, so its front is the same after the wait.
    async fn catch_up(&self) {
        let now_ms = store::unix_timestamp_ms();
        let mut delivered = 0usize;
        let still_waiting = loop {
            let (event, waiting) = {
                let mut queue = self.queued();
                queue
                    .retain(|queued| now_ms.saturating_sub(queued.created_at_ms) <= OFFLINE_TTL_MS);
                (
                    queue.front().map(|queued| queued.event.clone()),
                    queue.len(),
                )
            };
            let Some(event) = event else { break 0 };
            if !self.present(&event, None).await {
                break waiting;
            }
            self.queued().pop_front();
            delivered += 1;
        };
        if delivered + still_waiting > 0 {
            tracing::info!(delivered, still_waiting, "delivered waiting notifications");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::config::History;
    use crate::policy::Policy;
    use crate::protocol::{
        NodeCapabilities, NodePresence, NodePresentationKind, QuestionKind, WsServerFrame,
    };
    use crate::server::auth::AuthenticatedDevice;
    use crate::store::{DeviceRole, NewDevice, Store};

    struct LocalRecorder {
        items: Mutex<Vec<Presentation>>,
    }
    impl LocalRecorder {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                items: Mutex::new(Vec::new()),
            })
        }
        fn take(&self) -> Vec<Presentation> {
            std::mem::take(&mut *self.items.lock().unwrap())
        }
    }
    impl Presenter for LocalRecorder {
        fn present(&self, item: Presentation) {
            self.items.lock().unwrap().push(item);
        }
    }

    async fn setup_registry() -> (std::path::PathBuf, Arc<NodeRegistry>, Store) {
        let dir = std::env::temp_dir().join(format!(
            "hc-routing-unit-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (store, _) = Store::open(&dir, &History::default()).unwrap();
        let reg = Arc::new(NodeRegistry::new(store.clone(), Policy::default()));
        (dir, reg, store)
    }

    /// What a desktop was sent, in order.
    #[derive(Debug, Clone, PartialEq)]
    enum Seen {
        Shown(NodePresentation),
        /// Sent without asking whether it arrived.
        Status(NodePresentation),
        Dismissed(u64, Option<u64>),
    }

    /// A connected host node that answers, or refuses to show anything.
    struct FakeDesktop {
        id: String,
        conn_id: u64,
        seen: Arc<Mutex<Vec<Seen>>>,
        works: Arc<AtomicBool>,
    }

    impl FakeDesktop {
        async fn connect(reg: &Arc<NodeRegistry>, store: &Store, id: &str, locked: bool) -> Self {
            let dev = AuthenticatedDevice {
                id: id.to_string(),
                name: id.to_string(),
                role: DeviceRole::HostNode,
                platform: "linux".to_string(),
                capabilities: vec!["present".into(), "dismiss".into()],
                cert_serial: format!("ser-{id}"),
                cert_fingerprint: format!("fp-{id}"),
            };
            store
                .upsert_device(NewDevice {
                    id: dev.id.clone(),
                    name: dev.name.clone(),
                    role: dev.role,
                    platform: dev.platform.clone(),
                    cert_serial: Some(dev.cert_serial.clone()),
                    cert_fingerprint: Some(dev.cert_fingerprint.clone()),
                    capabilities: dev.capabilities.clone(),
                    created_at: store::unix_timestamp_ms(),
                })
                .await
                .unwrap();
            let (tx, mut frames) = mpsc::channel(128);
            let (conn_id, _) = reg.register(&dev, tx).await;
            let desktop = Self {
                id: id.to_string(),
                conn_id,
                seen: Arc::default(),
                works: Arc::new(AtomicBool::new(true)),
            };
            let (seen, works) = (Arc::clone(&desktop.seen), Arc::clone(&desktop.works));
            let registry = Arc::clone(reg);
            let id = id.to_string();
            tokio::spawn(async move {
                while let Some(frame) = frames.recv().await {
                    let saw = match frame {
                        WsServerFrame::NodeRpcRequest { rpc_id, rpc } => {
                            let NodeRpc::Present { item } = *rpc else {
                                panic!("unexpected {rpc:?}");
                            };
                            let works = works.load(Ordering::SeqCst);
                            // Before the reply, so that a test never sees it late.
                            if works {
                                seen.lock().unwrap().push(Seen::Shown(item));
                            }
                            let result = if works {
                                NodeRpcResult::Ok
                            } else {
                                NodeRpcResult::Error {
                                    code: NodeErrorCode::Failed,
                                    message: "no notifier".to_string(),
                                }
                            };
                            registry.resolve_rpc(&id, conn_id, &rpc_id, result);
                            continue;
                        }
                        WsServerFrame::PushEvent { event } => match *event {
                            PushEvent::Present { item, .. } => Seen::Status(item),
                            PushEvent::Dismiss {
                                conversation_id,
                                turn_id,
                                ..
                            } => Seen::Dismissed(conversation_id, turn_id),
                            other => panic!("unexpected {other:?}"),
                        },
                        other => panic!("unexpected {other:?}"),
                    };
                    seen.lock().unwrap().push(saw);
                }
            });
            desktop.report(reg, locked).await;
            desktop
        }

        async fn report(&self, reg: &NodeRegistry, locked: bool) {
            let presence = NodePresence {
                locked,
                capabilities: NodeCapabilities {
                    present: true,
                    dismiss: true,
                    ..Default::default()
                },
                ..Default::default()
            };
            reg.update_presence(&self.id, self.conn_id, presence).await;
        }

        async fn disconnect(self, reg: &NodeRegistry) {
            reg.unregister(&self.id, self.conn_id).await;
        }

        fn speaks(&self) -> bool {
            let seen = self.seen.lock().unwrap();
            let speaks = |seen: &Seen| matches!(seen, Seen::Shown(item) if item.speak);
            seen.iter().any(speaks)
        }

        /// The titles of what it shows, once that are `count`.
        async fn titles(&self, count: usize) -> Vec<String> {
            let shown = || -> Vec<String> {
                let seen = self.seen.lock().unwrap();
                seen.iter()
                    .filter_map(|seen| match seen {
                        Seen::Shown(item) => Some(item.title.clone()),
                        Seen::Status(_) | Seen::Dismissed(..) => None,
                    })
                    .collect()
            };
            wait_until(|| shown().len() >= count).await;
            shown()
        }
    }

    async fn wait_until(condition: impl Fn() -> bool) {
        for _ in 0..400 {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("waited too long");
    }

    /// Wait until everything handed to the router so far has been dealt with.
    async fn settle(router: &MultiHostPresenter) {
        let (done, wait) = oneshot::channel();
        router.queue(Job::Settled(done));
        wait.await.unwrap();
    }

    fn server(local: &Arc<LocalRecorder>, reg: &Arc<NodeRegistry>) -> MultiHostPresenter {
        let local = Arc::clone(local) as Arc<dyn Presenter>;
        MultiHostPresenter::new(local, Arc::clone(reg), Options::default())
    }

    fn notice(summary: &str, urgency: Urgency) -> Presentation {
        Presentation::Notice {
            summary: summary.to_string(),
            body: String::new(),
            urgency,
            replaces_id: None,
        }
    }

    fn question(cid: u64, tid: u64) -> Presentation {
        Presentation::ThreadQuestion {
            conversation_id: cid,
            turn_id: tid,
            profile: None,
            project_slug: None,
            question: "Continue?".to_string(),
            kind: QuestionKind::YesNo,
        }
    }

    /// Titled `answer <tid>` on a desktop.
    fn completion(cid: u64, tid: u64, elapsed_secs: u64, is_voice: bool) -> Presentation {
        Presentation::ThreadComplete {
            conversation_id: cid,
            turn_id: tid,
            request: "hi".to_string(),
            text: format!("answer {tid}"),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(elapsed_secs),
            is_voice,
            fast_return_secs: 30.0,
            schedule: None,
        }
    }

    #[tokio::test]
    async fn quick_and_spoken_answers_go_back_and_the_rest_to_the_active_desktop() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = server(&local, &reg);
        let asked = FakeDesktop::connect(&reg, &store, "node-a", true).await;
        let active = FakeDesktop::connect(&reg, &store, "node-b", false).await;
        for turn in 1..=4 {
            router.record_turn_origin(turn, turn, Some("node-a".to_string()));
        }

        router.present(completion(1, 1, 4, false));
        router.present(completion(2, 2, 90, true));
        router.present(completion(3, 3, 90, false));
        // A detached request turns the way back off.
        let mut detached = completion(4, 4, 1, false);
        if let Presentation::ThreadComplete {
            fast_return_secs, ..
        } = &mut detached
        {
            *fast_return_secs = 0.0;
        }
        router.present(detached);
        router.present(question(3, 5));
        router.present(notice("Brief", Urgency::Normal));
        settle(&router).await;

        assert_eq!(asked.titles(2).await, ["answer 1", "answer 2"]);
        assert_eq!(
            active.titles(4).await,
            ["answer 3", "answer 4", "Needs your input", "Brief"]
        );
        assert!(asked.speaks() && !active.speaks());
        assert!(
            local.take().is_empty(),
            "a server has no desktop of its own"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn status_goes_only_to_the_desktop_that_asked() {
        let (dir, reg, store) = setup_registry().await;
        let router = server(&LocalRecorder::new(), &reg);
        let asked = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        let other = FakeDesktop::connect(&reg, &store, "node-b", false).await;
        router.record_turn_origin(1, 10, Some("node-a".to_string()));
        for turn_id in [10, 11] {
            router.present(Presentation::ThreadStatus {
                conversation_id: turn_id,
                turn_id,
                profile: None,
                project_slug: None,
                status: "Reading".to_string(),
                icons: Vec::new(),
            });
        }
        settle(&router).await;
        wait_until(|| !asked.seen.lock().unwrap().is_empty()).await;
        let seen = asked.seen.lock().unwrap().clone();
        assert!(matches!(&seen[..], [Seen::Status(item)] if item.turn_id == Some(10)));
        assert!(other.seen.lock().unwrap().is_empty());
        assert_eq!(router.offline_queue_len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_missed_notification_is_delivered_once_when_a_desktop_connects() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = server(&local, &reg);
        router.present(completion(1, 10, 90, false));
        router.present(completion(2, 20, 90, false));
        // The newer answer of a conversation is the one that matters.
        router.present(completion(1, 11, 90, false));
        router.present(notice("Unimportant", Urgency::Low));
        for body in ["first", "second"] {
            router.present(Presentation::ScheduleNotice {
                name: "Backup".to_string(),
                body: body.to_string(),
                failed: false,
            });
        }
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 3);
        assert!(local.take().is_empty());

        let desktop = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        let caught_up = ["answer 20", "answer 11", "Backup"];
        assert_eq!(desktop.titles(3).await, caught_up);
        desktop.report(&reg, false).await;
        router.present(notice("Later", Urgency::Normal));
        assert_eq!(desktop.titles(4).await.last().unwrap(), "Later");
        assert_eq!(desktop.titles(4).await.len(), 4);
        assert_eq!(router.offline_queue_len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_locked_desktop_gets_it_when_unlocked() {
        let (dir, reg, store) = setup_registry().await;
        let router = server(&LocalRecorder::new(), &reg);
        let desktop = FakeDesktop::connect(&reg, &store, "node-a", true).await;
        router.present(completion(1, 10, 90, false));
        desktop.report(&reg, true).await;
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 1);
        assert!(desktop.seen.lock().unwrap().is_empty());

        desktop.report(&reg, false).await;
        assert_eq!(desktop.titles(1).await, ["answer 10"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_answered_question_is_not_delivered_later() {
        let (dir, reg, store) = setup_registry().await;
        let router = server(&LocalRecorder::new(), &reg);
        router.present(question(1, 10));
        router.present(question(2, 20));
        router.present(Presentation::DismissThreadQuestion { conversation_id: 1 });
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 1);

        let desktop = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        desktop.titles(1).await;
        settle(&router).await;
        let seen = desktop.seen.lock().unwrap().clone();
        assert!(matches!(&seen[..], [Seen::Shown(item)] if item.turn_id == Some(20)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_dismissal_reaches_every_desktop_after_its_question() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = server(&local, &reg);
        let active = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        let locked = FakeDesktop::connect(&reg, &store, "node-b", true).await;
        router.present(question(1, 10));
        router.present(Presentation::DismissThreadQuestion { conversation_id: 1 });
        wait_until(|| active.seen.lock().unwrap().len() == 2).await;
        wait_until(|| locked.seen.lock().unwrap().len() == 1).await;
        let seen = active.seen.lock().unwrap().clone();
        assert!(matches!(
            &seen[..],
            [Seen::Shown(_), Seen::Dismissed(1, None)]
        ));
        assert_eq!(*locked.seen.lock().unwrap(), [Seen::Dismissed(1, None)]);
        assert_eq!(local.take().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_cancelled_turn_only_takes_down_what_is_up() {
        let (dir, reg, store) = setup_registry().await;
        let router = server(&LocalRecorder::new(), &reg);
        let desktop = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        router.present(Presentation::Failure {
            conversation_id: 1,
            turn_id: 10,
            reason: FailReason::Cancelled,
            message: String::new(),
            profile: None,
            icons: Vec::new(),
        });
        wait_until(|| !desktop.seen.lock().unwrap().is_empty()).await;
        let seen = desktop.seen.lock().unwrap().clone();
        assert_eq!(seen, [Seen::Dismissed(1, Some(10))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_desktop_that_cannot_show_it_does_not_swallow_it() {
        let (dir, reg, store) = setup_registry().await;
        let router = server(&LocalRecorder::new(), &reg);
        let broken = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        broken.works.store(false, Ordering::SeqCst);
        router.present(completion(1, 10, 90, false));
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 1);

        // Another one gets it, although the broken one asked.
        let other = FakeDesktop::connect(&reg, &store, "node-b", false).await;
        assert_eq!(other.titles(1).await, ["answer 10"]);
        router.record_turn_origin(2, 20, Some("node-a".to_string()));
        router.present(completion(2, 20, 1, true));
        assert_eq!(other.titles(2).await, ["answer 10", "answer 20"]);
        assert!(!other.speaks());

        // Gone for good: the next one waits, and the broken one works again.
        other.disconnect(&reg).await;
        router.record_turn_origin(3, 30, Some("node-a".to_string()));
        router.present(completion(3, 30, 90, true));
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 1);
        broken.works.store(true, Ordering::SeqCst);
        broken.report(&reg, false).await;
        assert_eq!(broken.titles(1).await, ["answer 30"]);
        assert!(!broken.speaks(), "too late to be spoken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn only_so_many_wait_and_not_for_ever() {
        let (dir, reg, store) = setup_registry().await;
        let router = server(&LocalRecorder::new(), &reg);
        let count = MAX_OFFLINE_QUEUE_LEN as u64 + 2;
        for turn in 1..=count {
            router.present(completion(turn, turn, 90, false));
        }
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), MAX_OFFLINE_QUEUE_LEN);

        for queued in router.waiting.lock().unwrap().iter_mut().skip(1) {
            queued.created_at_ms -= OFFLINE_TTL_MS + 1;
        }
        let desktop = FakeDesktop::connect(&reg, &store, "node-a", false).await;
        assert_eq!(desktop.titles(1).await, ["answer 3"], "the two oldest went");
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 0);
        assert_eq!(desktop.titles(1).await.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_daemon_with_a_desktop_shows_everything_there_without_nodes() {
        let (dir, reg, _store) = setup_registry().await;
        let local = LocalRecorder::new();
        let options = Options {
            has_own_desktop: true,
            ..Options::default()
        };
        let router =
            MultiHostPresenter::new(Arc::clone(&local) as Arc<dyn Presenter>, reg, options);
        router.record_turn_origin(9, 90, None);
        router.present(completion(9, 90, 120, false));
        router.present(question(9, 91));
        router.present(notice("Local", Urgency::Normal));
        assert_eq!(local.take().len(), 3);
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn register_mobile(
        reg: &NodeRegistry,
        store: &Store,
        id: &str,
        phone_notify: bool,
    ) -> (u64, mpsc::Receiver<WsServerFrame>) {
        let dev = AuthenticatedDevice {
            id: id.to_string(),
            name: id.to_string(),
            role: DeviceRole::Mobile,
            platform: "android".to_string(),
            capabilities: Vec::new(),
            cert_serial: format!("ser-{id}"),
            cert_fingerprint: format!("fp-{id}"),
        };
        store
            .upsert_device(NewDevice {
                id: dev.id.clone(),
                name: dev.name.clone(),
                role: dev.role,
                platform: dev.platform.clone(),
                cert_serial: Some(dev.cert_serial.clone()),
                cert_fingerprint: Some(dev.cert_fingerprint.clone()),
                capabilities: dev.capabilities.clone(),
                created_at: store::unix_timestamp_ms(),
            })
            .await
            .unwrap();
        let (tx, rx) = mpsc::channel(32);
        let (conn_id, _) = reg.register(&dev, tx).await;
        reg.update_presence(
            id,
            conn_id,
            NodePresence {
                capabilities: NodeCapabilities {
                    phone_notify,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await;
        (conn_id, rx)
    }

    #[tokio::test]
    async fn scheduled_and_mobile_origin_push_routing_and_reconnect_replay() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = server(&local, &reg);

        // Online mobile with phone_notify, zero desktop hosts online.
        let (conn_m, mut rx_m) = register_mobile(&reg, &store, "mob-1", true).await;

        // An answer of a schedule goes to the phone and also waits for a desktop.
        router.present(Presentation::ThreadComplete {
            conversation_id: 10,
            turn_id: 100,
            request: "morning-digest".to_string(),
            text: "Sunny and 18C.".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(1),
            is_voice: false,
            fast_return_secs: 0.0,
            schedule: Some("Morning Brief".to_string()),
        });
        assert!(matches!(
            rx_m.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { conversation_id: Some(10), turn_id: Some(100), ref item, .. }
                    if item.title == "Morning Brief"
                        && item.body == "Sunny and 18C."
                        && item.kind == NodePresentationKind::Completion
                        && !item.speak)
        ));
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 1);

        // So does the answer to a message the user sent themselves in a messenger.
        router.present(Presentation::ThreadComplete {
            conversation_id: 11,
            turn_id: 110,
            request: format!(
                "{}signal — x]\nis it raining",
                crate::messenger::SELF_CHAT_PREFIX
            ),
            text: "No.".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(1),
            is_voice: false,
            fast_return_secs: 0.0,
            schedule: None,
        });
        assert!(matches!(
            rx_m.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { turn_id: Some(110), ref item, .. }
                    if item.body == "No.")
        ));
        settle(&router).await;
        assert_eq!(router.offline_queue_len(), 2);

        // Non-turn schedule event (e.g. reminder) delivers to mobile.
        router.present(Presentation::ScheduleNotice {
            name: "Reminder: timer-5m".to_string(),
            body: "Tea is ready".to_string(),
            failed: false,
        });
        assert!(matches!(
            rx_m.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { conversation_id: None, turn_id: None, ref item, .. }
                    if item.title == "Reminder: timer-5m"
                        && item.body == "Tea is ready"
                        && item.kind == NodePresentationKind::Notification)
        ));

        // Mobile-originated detached completion, question, and failure deliver only to mob-1.
        let long_req = "Please summarize the entire quarterly roadmap document with every single milestone and action item";
        router.record_turn_origin(20, 200, Some("mob-1".to_string()));
        router.present(Presentation::ThreadComplete {
            conversation_id: 20,
            turn_id: 200,
            request: long_req.to_string(),
            text: "Here is the summary.".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(45),
            is_voice: false,
            fast_return_secs: 0.0,
            schedule: None,
        });
        match rx_m.try_recv().unwrap() {
            WsServerFrame::PushEvent { event } => match *event {
                PushEvent::Present {
                    conversation_id,
                    turn_id,
                    item,
                    ..
                } => {
                    assert_eq!(conversation_id, Some(20));
                    assert_eq!(turn_id, Some(200));
                    assert_eq!(item.title.chars().count(), 60);
                    assert!(item.title.ends_with('…'));
                    assert_eq!(item.body, "Here is the summary.");
                    assert_eq!(item.kind, NodePresentationKind::Completion);
                }
                other => panic!("expected Present, got {other:?}"),
            },
            other => panic!("expected PushEvent, got {other:?}"),
        }
        assert!(local.take().is_empty());

        router.record_turn_origin(21, 201, Some("mob-1".to_string()));
        router.present(Presentation::ThreadQuestion {
            conversation_id: 21,
            turn_id: 201,
            profile: None,
            project_slug: None,
            question: "Confirm booking?".to_string(),
            kind: QuestionKind::YesNo,
        });
        assert!(matches!(
            rx_m.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { conversation_id: Some(21), turn_id: Some(201), ref item, .. }
                    if item.title == "Needs your input" && item.actions.len() == 3 && item.body == "Confirm booking?" && item.kind == NodePresentationKind::Question)
        ));
        assert!(local.take().is_empty());

        router.present(Presentation::DismissThreadQuestion {
            conversation_id: 21,
        });
        assert!(matches!(
            rx_m.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Dismiss { conversation_id: 21, turn_id: None, .. })
        ));
        assert_eq!(local.take().len(), 1);

        router.record_turn_origin(22, 202, Some("mob-1".to_string()));
        router.present(Presentation::Failure {
            conversation_id: 22,
            turn_id: 202,
            reason: crate::protocol::FailReason::AgentError,
            message: "timed out".to_string(),
            profile: None,
            icons: Vec::new(),
        });
        assert!(matches!(
            rx_m.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { conversation_id: Some(22), turn_id: Some(202), ref item, .. }
                    if item.title == "Computer refused the request" && item.body == "timed out")
        ));
        assert!(local.take().is_empty());

        // Disconnect mob-1 and verify offline buffering + schedule replay on reconnect.
        reg.unregister("mob-1", conn_m).await;

        // Pending mobile question gets dismissed before reconnect -> must NOT replay.
        router.record_turn_origin(30, 300, Some("mob-1".to_string()));
        router.present(Presentation::ThreadQuestion {
            conversation_id: 30,
            turn_id: 300,
            profile: None,
            project_slug: None,
            question: "Stale?".to_string(),
            kind: QuestionKind::YesNo,
        });
        router.present(Presentation::DismissThreadQuestion {
            conversation_id: 30,
        });

        // Pending mobile completion survives and flushes on reconnect.
        router.record_turn_origin(31, 301, Some("mob-1".to_string()));
        router.present(Presentation::ThreadComplete {
            conversation_id: 31,
            turn_id: 301,
            request: "   ".to_string(),
            text: "Buffered reply".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(10),
            is_voice: false,
            fast_return_secs: 0.0,
            schedule: None,
        });

        // Scheduled event emitted while offline replays on reconnect (earlier ones do NOT duplicate).
        router.present(Presentation::ScheduleNotice {
            name: "Reminder: stretch".to_string(),
            body: "Stand up!".to_string(),
            failed: false,
        });

        let (_conn_m2, mut rx_m2) = register_mobile(&reg, &store, "mob-1", true).await;
        match rx_m2.try_recv().unwrap() {
            WsServerFrame::PushEvent { event } => match *event {
                PushEvent::Present {
                    conversation_id,
                    turn_id,
                    item,
                    ..
                } => {
                    assert_eq!(conversation_id, Some(31));
                    assert_eq!(turn_id, Some(301));
                    assert_eq!(item.title, "Hey Computer");
                    assert_eq!(item.body, "Buffered reply");
                }
                other => panic!("expected buffered completion, got {other:?}"),
            },
            other => panic!("expected PushEvent, got {other:?}"),
        }
        assert!(matches!(
            rx_m2.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { conversation_id: None, turn_id: None, ref item, .. }
                    if item.title == "Reminder: stretch" && item.body == "Stand up!")
        ));
        assert!(rx_m2.try_recv().is_err());

        // Subsequent presence heartbeat must not duplicate already-delivered schedule pushes.
        reg.update_presence(
            "mob-1",
            _conn_m2,
            NodePresence {
                capabilities: NodeCapabilities {
                    phone_notify: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await;
        assert!(rx_m2.try_recv().is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
