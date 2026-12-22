//! `B2-1` Active-Host Smart Routing and bounded offline notification queue.
//!
//! Wraps a local fallback [`Presenter`] and a live [`NodeRegistry`]:
//! - When no remote nodes are connected and no remote origin is recorded, all
//!   events pass straight through to the local fallback presenter (keeping
//!   single-host daemon mode and existing tests unchanged).
//! - Fast/voice answers and live status updates route to the originating
//!   `device_id` when connected.
//! - Long-horizon completions, `ThreadQuestion` (`ask_user`), proactive briefs,
//!   and drafts route to the most active unlocked desktop node.
//! - If no eligible node is online, payloads enqueue into a bounded
//!   `offline_queue` (cap 64, dropping oldest on overflow); nothing delivers it
//!   yet, it is only exposed through [`MultiHostPresenter::drain_offline_queue`].
//! - `DismissThreadQuestion` broadcasts [`PushEvent::Dismiss`] to all connected
//!   nodes and forwards to the local fallback presenter.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;
use uuid::Uuid;

use crate::present::{Presentation, Presenter, Urgency};
use crate::protocol::{NodePresentation, NodePresentationKind, NodeUrgency, PushEvent};
use crate::server::nodes::NodeRegistry;
use crate::store;

/// Maximum buffered offline push notifications before dropping the oldest.
pub const MAX_OFFLINE_QUEUE_LEN: usize = 64;
/// Maximum cached `(turn_id / conversation_id) -> origin_device_id` mappings.
const MAX_ORIGIN_ENTRIES: usize = 256;
/// Default fast-return threshold separating immediate origin replies from
/// long-horizon completions routed to the active unlocked desktop.
pub const DEFAULT_FAST_RETURN_SECS: f64 = 30.0;

/// A presentation payload buffered when no eligible remote host node is online.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPush {
    pub event_id: String,
    pub conversation_id: Option<u64>,
    pub turn_id: Option<u64>,
    pub item: NodePresentation,
    pub created_at_ms: i64,
}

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

#[derive(Default)]
struct ScheduleTitleMap {
    by_turn: HashMap<u64, String>,
    turn_order: VecDeque<u64>,
    by_conv: HashMap<u64, String>,
    conv_order: VecDeque<u64>,
}

impl ScheduleTitleMap {
    fn record(&mut self, conversation_id: u64, turn_id: u64, name: String) {
        if self.by_turn.insert(turn_id, name.clone()).is_none() {
            self.turn_order.push_back(turn_id);
            while self.turn_order.len() > MAX_ORIGIN_ENTRIES {
                if let Some(old) = self.turn_order.pop_front() {
                    self.by_turn.remove(&old);
                }
            }
        }
        if self.by_conv.insert(conversation_id, name).is_none() {
            self.conv_order.push_back(conversation_id);
            while self.conv_order.len() > MAX_ORIGIN_ENTRIES {
                if let Some(old) = self.conv_order.pop_front() {
                    self.by_conv.remove(&old);
                }
            }
        }
    }

    fn lookup(&self, conversation_id: Option<u64>, turn_id: Option<u64>) -> Option<String> {
        if let Some(tid) = turn_id
            && let Some(title) = self.by_turn.get(&tid)
        {
            return Some(title.clone());
        }
        if let Some(cid) = conversation_id
            && let Some(title) = self.by_conv.get(&cid)
        {
            return Some(title.clone());
        }
        None
    }
}

fn compact_prompt_title(request: &str) -> String {
    const MAX_TITLE_CHARS: usize = 60;
    let compact = request.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return "Hey Computer".to_string();
    }
    if compact.chars().count() <= MAX_TITLE_CHARS {
        compact
    } else {
        let mut out: String = compact.chars().take(MAX_TITLE_CHARS - 1).collect();
        out.push('…');
        out
    }
}

/// Smart-routing [`Presenter`] implementing `B2-1` across connected host nodes
/// with local fallback and a bounded offline queue.
pub struct MultiHostPresenter {
    local: Arc<dyn Presenter>,
    nodes: Arc<NodeRegistry>,
    offline_queue: Mutex<VecDeque<QueuedPush>>,
    origins: Mutex<OriginMap>,
    schedules: Mutex<ScheduleTitleMap>,
    fast_return_secs_override: Option<f64>,
}

impl MultiHostPresenter {
    pub fn new(local: Arc<dyn Presenter>, nodes: Arc<NodeRegistry>) -> Self {
        Self {
            local,
            nodes,
            offline_queue: Mutex::new(VecDeque::new()),
            origins: Mutex::new(OriginMap::default()),
            schedules: Mutex::new(ScheduleTitleMap::default()),
            fast_return_secs_override: None,
        }
    }

    /// Override the fast-return threshold used to classify `ThreadComplete`
    /// as fast origin return vs. long-horizon completion (ignored when a
    /// completion explicitly sets `fast_return_secs <= 0.0`).
    pub fn with_fast_return_secs(mut self, secs: f64) -> Self {
        self.fast_return_secs_override = Some(secs.max(0.0));
        self
    }

    fn prune_offline_queue(&self, conversation_id: u64, turn_id: Option<u64>) {
        let mut q = self
            .offline_queue
            .lock()
            .expect("offline queue mutex poisoned");
        q.retain(|entry| {
            entry.conversation_id != Some(conversation_id)
                || turn_id.is_some_and(|tid| entry.turn_id != Some(tid))
        });
    }

    /// Drain all queued offline push notifications in FIFO order.
    pub fn drain_offline_queue(&self) -> Vec<QueuedPush> {
        self.offline_queue
            .lock()
            .expect("offline queue mutex poisoned")
            .drain(..)
            .collect()
    }

    /// Number of currently queued offline push notifications.
    pub fn offline_queue_len(&self) -> usize {
        self.offline_queue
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

    fn schedule_for(&self, conversation_id: Option<u64>, turn_id: Option<u64>) -> Option<String> {
        self.schedules
            .lock()
            .expect("schedule title map mutex poisoned")
            .lookup(conversation_id, turn_id)
    }

    fn enqueue_offline(
        &self,
        conversation_id: Option<u64>,
        turn_id: Option<u64>,
        item: NodePresentation,
    ) {
        let event_id = Uuid::new_v4().to_string();
        let kind = item.kind;
        let queued = QueuedPush {
            event_id: event_id.clone(),
            conversation_id,
            turn_id,
            item,
            created_at_ms: store::unix_timestamp_ms(),
        };
        let mut q = self
            .offline_queue
            .lock()
            .expect("offline queue mutex poisoned");
        let dropped = if q.len() >= MAX_OFFLINE_QUEUE_LEN {
            q.pop_front();
            true
        } else {
            false
        };
        q.push_back(queued);
        let len = q.len();
        drop(q);
        tracing::info!(
            event_id = %event_id,
            conversation_id,
            turn_id,
            ?kind,
            queue_len = len,
            dropped_oldest = dropped,
            "queued notification for offline delivery (no eligible desktop node)"
        );
    }

    fn push_to_device(
        &self,
        device_id: &str,
        conversation_id: Option<u64>,
        turn_id: Option<u64>,
        item: NodePresentation,
    ) -> bool {
        let event_id = Uuid::new_v4().to_string();
        let event = PushEvent::Present {
            event_id,
            conversation_id,
            turn_id,
            item,
        };
        self.nodes.push_event(device_id, event)
    }

    fn route_to_active_desktop_or_queue(
        &self,
        conversation_id: Option<u64>,
        turn_id: Option<u64>,
        item: NodePresentation,
    ) {
        if let Some(desktop) = self.nodes.active_unlocked_desktop(None)
            && self.push_to_device(&desktop.device_id, conversation_id, turn_id, item.clone())
        {
            return;
        }
        self.enqueue_offline(conversation_id, turn_id, item);
    }

    fn should_passthrough_local(&self, origin: Option<&str>) -> bool {
        origin.is_none() && self.nodes.list_hosts().is_empty()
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

    fn record_schedule_turn(&self, conversation_id: u64, turn_id: u64, schedule_name: String) {
        self.schedules
            .lock()
            .expect("schedule title map mutex poisoned")
            .record(conversation_id, turn_id, schedule_name.clone());
        self.local
            .record_schedule_turn(conversation_id, turn_id, schedule_name);
    }

    fn notify_schedule_event(&self, title: String, body: String, urgency: Urgency) {
        let node_urgency = match urgency {
            Urgency::Low => NodeUrgency::Low,
            Urgency::Normal => NodeUrgency::Normal,
        };
        self.nodes.deliver_schedule_to_mobile(PushEvent::Present {
            event_id: Uuid::new_v4().to_string(),
            conversation_id: None,
            turn_id: None,
            item: NodePresentation {
                title,
                body,
                urgency: node_urgency,
                conversation_id: None,
                turn_id: None,
                kind: NodePresentationKind::Notification,
                speak: false,
            },
        });
    }

    fn present(&self, item: Presentation) {
        match &item {
            Presentation::DismissThreadQuestion { conversation_id } => {
                if let Some(dev_id) = self.origin_for(Some(*conversation_id), None)
                    && self.nodes.is_known_mobile(&dev_id)
                {
                    self.nodes
                        .dismiss_on_mobile(&dev_id, *conversation_id, None, "answered");
                }
                self.prune_offline_queue(*conversation_id, None);
                self.nodes
                    .broadcast_dismiss(*conversation_id, None, "answered", None);
                self.local.present(item);
            }
            Presentation::ThreadSilentComplete {
                conversation_id,
                turn_id,
            } => {
                if let Some(dev_id) = self.origin_for(Some(*conversation_id), Some(*turn_id))
                    && self.nodes.is_known_mobile(&dev_id)
                {
                    self.nodes.dismiss_on_mobile(
                        &dev_id,
                        *conversation_id,
                        Some(*turn_id),
                        "silent_complete",
                    );
                }
                self.prune_offline_queue(*conversation_id, Some(*turn_id));
                self.nodes.broadcast_dismiss(
                    *conversation_id,
                    Some(*turn_id),
                    "silent_complete",
                    None,
                );
                self.local.present(item);
            }
            Presentation::SpeechStart { .. }
            | Presentation::SpeechChunk { .. }
            | Presentation::SpeechFinish { .. } => {
                self.local.present(item);
            }
            Presentation::ThreadStatus {
                conversation_id,
                turn_id,
                status,
                ..
            } => {
                let origin = self.origin_for(Some(*conversation_id), Some(*turn_id));
                if let Some(dev_id) = origin.as_deref() {
                    let payload = NodePresentation {
                        title: "Working…".to_string(),
                        body: status.clone(),
                        urgency: NodeUrgency::Low,
                        conversation_id: Some(*conversation_id),
                        turn_id: Some(*turn_id),
                        kind: NodePresentationKind::Notification,
                        speak: false,
                    };
                    if self.push_to_device(dev_id, Some(*conversation_id), Some(*turn_id), payload)
                    {
                        return;
                    }
                    // Origin is offline; do not spam other desktops with transient status.
                    return;
                }
                self.local.present(item);
            }
            Presentation::ThreadComplete {
                conversation_id,
                turn_id,
                request,
                text,
                elapsed,
                is_voice,
                fast_return_secs,
                ..
            } => {
                let origin = self.origin_for(Some(*conversation_id), Some(*turn_id));
                let schedule_title = self.schedule_for(Some(*conversation_id), Some(*turn_id));
                if let Some(title) = schedule_title {
                    let mobile_payload = NodePresentation {
                        title,
                        body: text.clone(),
                        urgency: NodeUrgency::Normal,
                        conversation_id: Some(*conversation_id),
                        turn_id: Some(*turn_id),
                        kind: NodePresentationKind::Completion,
                        speak: false,
                    };
                    self.nodes.deliver_schedule_to_mobile(PushEvent::Present {
                        event_id: Uuid::new_v4().to_string(),
                        conversation_id: Some(*conversation_id),
                        turn_id: Some(*turn_id),
                        item: mobile_payload,
                    });
                } else if let Some(dev_id) = origin.as_deref()
                    && self.nodes.is_known_mobile(dev_id)
                {
                    let mobile_payload = NodePresentation {
                        title: compact_prompt_title(request),
                        body: text.clone(),
                        urgency: NodeUrgency::Normal,
                        conversation_id: Some(*conversation_id),
                        turn_id: Some(*turn_id),
                        kind: NodePresentationKind::Completion,
                        speak: false,
                    };
                    self.nodes.deliver_to_mobile(
                        dev_id,
                        PushEvent::Present {
                            event_id: Uuid::new_v4().to_string(),
                            conversation_id: Some(*conversation_id),
                            turn_id: Some(*turn_id),
                            item: mobile_payload,
                        },
                    );
                    return;
                }
                if self.should_passthrough_local(origin.as_deref()) {
                    self.local.present(item);
                    return;
                }
                // `fast_return_secs <= 0.0` explicitly disables fast-return
                // (scheduled/automated briefs & detached streams); never replace
                // zero with a positive default.
                let threshold = if *fast_return_secs <= 0.0 {
                    0.0
                } else {
                    self.fast_return_secs_override.unwrap_or(*fast_return_secs)
                };
                let is_fast_or_voice =
                    threshold > 0.0 && (*is_voice || elapsed.as_secs_f64() <= threshold);
                let payload = NodePresentation {
                    title: String::new(),
                    body: text.clone(),
                    urgency: NodeUrgency::Normal,
                    conversation_id: Some(*conversation_id),
                    turn_id: Some(*turn_id),
                    kind: NodePresentationKind::Completion,
                    speak: *is_voice,
                };
                if is_fast_or_voice && let Some(dev_id) = origin.as_deref() {
                    if self.push_to_device(
                        dev_id,
                        Some(*conversation_id),
                        Some(*turn_id),
                        payload.clone(),
                    ) {
                        return;
                    }
                    self.route_to_active_desktop_or_queue(
                        Some(*conversation_id),
                        Some(*turn_id),
                        payload,
                    );
                    return;
                }
                // Long-horizon completion, proactive brief (`fast_return_secs <= 0.0`),
                // or origin-less turn -> active unlocked desktop, else offline queue.
                self.route_to_active_desktop_or_queue(
                    Some(*conversation_id),
                    Some(*turn_id),
                    payload,
                );
            }
            Presentation::ThreadQuestion {
                conversation_id,
                turn_id,
                question,
                ..
            } => {
                let origin = self.origin_for(Some(*conversation_id), Some(*turn_id));
                if let Some(dev_id) = origin.as_deref()
                    && self.nodes.is_known_mobile(dev_id)
                {
                    self.nodes.deliver_to_mobile(
                        dev_id,
                        PushEvent::Present {
                            event_id: Uuid::new_v4().to_string(),
                            conversation_id: Some(*conversation_id),
                            turn_id: Some(*turn_id),
                            item: NodePresentation {
                                title: "Question".to_string(),
                                body: question.clone(),
                                urgency: NodeUrgency::Normal,
                                conversation_id: Some(*conversation_id),
                                turn_id: Some(*turn_id),
                                kind: NodePresentationKind::Question,
                                speak: false,
                            },
                        },
                    );
                    return;
                }
                if self.should_passthrough_local(origin.as_deref()) {
                    self.local.present(item);
                    return;
                }
                let payload = NodePresentation {
                    title: "Question".to_string(),
                    body: question.clone(),
                    urgency: NodeUrgency::Normal,
                    conversation_id: Some(*conversation_id),
                    turn_id: Some(*turn_id),
                    kind: NodePresentationKind::Question,
                    speak: false,
                };
                self.route_to_active_desktop_or_queue(
                    Some(*conversation_id),
                    Some(*turn_id),
                    payload,
                );
            }
            Presentation::DraftReady {
                turn_id,
                channel,
                sender,
                draft_text,
                ..
            } => {
                let origin = self.origin_for(None, *turn_id);
                if self.should_passthrough_local(origin.as_deref()) {
                    self.local.present(item);
                    return;
                }
                let title = format!("Draft ({channel}): {sender}");
                let payload = NodePresentation {
                    title,
                    body: draft_text.clone(),
                    urgency: NodeUrgency::Normal,
                    conversation_id: None,
                    turn_id: *turn_id,
                    kind: NodePresentationKind::Draft,
                    speak: false,
                };
                self.route_to_active_desktop_or_queue(None, *turn_id, payload);
            }
            Presentation::Notice {
                summary,
                body,
                urgency,
                ..
            } => {
                if self.nodes.list_hosts().is_empty() {
                    self.local.present(item);
                    return;
                }
                let node_urgency = match urgency {
                    Urgency::Low => NodeUrgency::Low,
                    Urgency::Normal => NodeUrgency::Normal,
                };
                let payload = NodePresentation {
                    title: summary.clone(),
                    body: body.clone(),
                    urgency: node_urgency,
                    conversation_id: None,
                    turn_id: None,
                    kind: NodePresentationKind::Notification,
                    speak: false,
                };
                self.route_to_active_desktop_or_queue(None, None, payload);
            }
            Presentation::Error { summary, body, .. } => {
                if self.nodes.list_hosts().is_empty() {
                    self.local.present(item);
                    return;
                }
                let payload = NodePresentation {
                    title: summary.clone(),
                    body: body.clone(),
                    urgency: NodeUrgency::Normal,
                    conversation_id: None,
                    turn_id: None,
                    kind: NodePresentationKind::Notification,
                    speak: false,
                };
                self.route_to_active_desktop_or_queue(None, None, payload);
            }
            Presentation::Failure {
                conversation_id,
                turn_id,
                message,
                ..
            } => {
                let origin = self.origin_for(Some(*conversation_id), Some(*turn_id));
                if let Some(dev_id) = origin.as_deref()
                    && self.nodes.is_known_mobile(dev_id)
                {
                    self.nodes.deliver_to_mobile(
                        dev_id,
                        PushEvent::Present {
                            event_id: Uuid::new_v4().to_string(),
                            conversation_id: Some(*conversation_id),
                            turn_id: Some(*turn_id),
                            item: NodePresentation {
                                title: "Request failed".to_string(),
                                body: message.clone(),
                                urgency: NodeUrgency::Normal,
                                conversation_id: Some(*conversation_id),
                                turn_id: Some(*turn_id),
                                kind: NodePresentationKind::Notification,
                                speak: false,
                            },
                        },
                    );
                    return;
                }
                if self.should_passthrough_local(origin.as_deref()) {
                    self.local.present(item);
                    return;
                }
                let payload = NodePresentation {
                    title: "Request failed".to_string(),
                    body: message.clone(),
                    urgency: NodeUrgency::Normal,
                    conversation_id: Some(*conversation_id),
                    turn_id: Some(*turn_id),
                    kind: NodePresentationKind::Notification,
                    speak: false,
                };
                if let Some(dev_id) = origin.as_deref()
                    && self.push_to_device(
                        dev_id,
                        Some(*conversation_id),
                        Some(*turn_id),
                        payload.clone(),
                    )
                {
                    return;
                }
                self.route_to_active_desktop_or_queue(
                    Some(*conversation_id),
                    Some(*turn_id),
                    payload,
                );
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::mpsc;

    use crate::config::History;
    use crate::policy::Policy;
    use crate::protocol::{NodeCapabilities, NodePresence, QuestionKind, WsServerFrame};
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

    async fn register_node(
        reg: &NodeRegistry,
        store: &Store,
        id: &str,
        locked: bool,
        idle_secs: u64,
    ) -> (u64, mpsc::Receiver<WsServerFrame>) {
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
        let (tx, rx) = mpsc::channel(16);
        let (conn_id, _) = reg.register(&dev, tx).await;
        reg.update_presence(
            id,
            conn_id,
            NodePresence {
                locked,
                idle_secs,
                capabilities: NodeCapabilities {
                    present: true,
                    dismiss: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await;
        (conn_id, rx)
    }

    fn completion(cid: u64, tid: u64, elapsed_secs: u64, is_voice: bool) -> Presentation {
        Presentation::ThreadComplete {
            conversation_id: cid,
            turn_id: tid,
            request: "hi".to_string(),
            text: "answer".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(elapsed_secs),
            is_voice,
            fast_return_secs: 30.0,
        }
    }

    #[tokio::test]
    async fn b2_1_origin_fast_return_and_long_horizon_desktop_routing() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = MultiHostPresenter::new(local.clone(), Arc::clone(&reg));

        let (_ca, mut rx_a) = register_node(&reg, &store, "node-a", true, 0).await;
        let (_cb, mut rx_b) = register_node(&reg, &store, "node-b", false, 5).await;

        // Fast voice return -> routes back to origin node-a even though locked.
        router.record_turn_origin(1, 10, Some("node-a".to_string()));
        router.present(completion(1, 10, 4, true));
        assert!(matches!(
            rx_a.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { turn_id: Some(10), ref item, .. } if item.speak && item.title.is_empty())
        ));
        assert!(rx_b.try_recv().is_err());

        // Long-horizon completion -> active unlocked desktop (node-b), titleless.
        router.record_turn_origin(2, 20, Some("node-a".to_string()));
        router.present(completion(2, 20, 90, false));
        assert!(matches!(
            rx_b.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { turn_id: Some(20), ref item, .. } if item.title.is_empty())
        ));
        assert!(rx_a.try_recv().is_err());

        // Runtime question -> active unlocked desktop (node-b).
        router.present(Presentation::ThreadQuestion {
            conversation_id: 2,
            turn_id: 21,
            profile: None,
            project_slug: None,
            question: "Continue?".to_string(),
            kind: QuestionKind::YesNo,
        });
        assert!(matches!(
            rx_b.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { turn_id: Some(21), ref item, .. } if item.kind == NodePresentationKind::Question)
        ));

        // Proactive notice -> active unlocked desktop (node-b).
        router.present(Presentation::Notice {
            summary: "Brief".to_string(),
            body: "Daily summary".to_string(),
            urgency: Urgency::Normal,
            replaces_id: None,
        });
        assert!(matches!(
            rx_b.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { ref item, .. } if item.title == "Brief")
        ));
        assert!(local.take().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn b2_1_cross_device_dismiss_and_all_offline_queue() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = MultiHostPresenter::new(local.clone(), Arc::clone(&reg));

        let (conn_a, mut rx_a) = register_node(&reg, &store, "node-a", true, 0).await;
        let (conn_b, mut rx_b) = register_node(&reg, &store, "node-b", true, 0).await;

        // Cross-device dismiss reaches all nodes and local fallback.
        router.present(Presentation::DismissThreadQuestion {
            conversation_id: 77,
        });
        for rx in [&mut rx_a, &mut rx_b] {
            assert!(matches!(
                rx.try_recv().unwrap(),
                WsServerFrame::PushEvent { event }
                    if matches!(*event, PushEvent::Dismiss { conversation_id: 77, .. })
            ));
        }
        assert_eq!(local.take().len(), 1);

        // Both nodes are locked -> long-horizon completion queues into offline_queue.
        router.record_turn_origin(3, 30, Some("node-a".to_string()));
        router.present(completion(3, 30, 120, false));
        assert_eq!(router.offline_queue_len(), 1);

        // Unregister both -> fast return from remote origin also queues instead of dropping.
        reg.unregister("node-a", conn_a).await;
        reg.unregister("node-b", conn_b).await;
        router.present(completion(3, 31, 2, false));
        assert_eq!(router.offline_queue_len(), 2);

        // Queue caps at MAX_OFFLINE_QUEUE_LEN, dropping oldest.
        for i in 0..MAX_OFFLINE_QUEUE_LEN {
            router.record_turn_origin(100, 1000 + i as u64, Some("node-a".to_string()));
            router.present(completion(100, 1000 + i as u64, 90, false));
        }
        assert_eq!(router.offline_queue_len(), MAX_OFFLINE_QUEUE_LEN);
        let drained = router.drain_offline_queue();
        assert_eq!(drained.len(), MAX_OFFLINE_QUEUE_LEN);
        assert_eq!(drained.first().unwrap().turn_id, Some(1000));
        assert_eq!(router.offline_queue_len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn passthrough_to_local_when_no_nodes_and_no_remote_origin() {
        let (dir, reg, _store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = MultiHostPresenter::new(local.clone(), reg);

        router.record_turn_origin(9, 90, None);
        router.present(completion(9, 90, 120, false));
        router.present(Presentation::Notice {
            summary: "Local".to_string(),
            body: "Hi".to_string(),
            urgency: Urgency::Normal,
            replaces_id: None,
        });
        assert_eq!(local.take().len(), 2);
        assert_eq!(router.offline_queue_len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn b2_1_proactive_brief_zero_fast_return_and_dismiss_prunes_offline_queue() {
        let (dir, reg, store) = setup_registry().await;
        let local = LocalRecorder::new();
        let router = MultiHostPresenter::new(local.clone(), Arc::clone(&reg));

        let (conn_a, mut rx_a) = register_node(&reg, &store, "node-a", true, 0).await;
        let (conn_b, mut rx_b) = register_node(&reg, &store, "node-b", false, 3).await;

        // Proactive brief (`fast_return_secs = 0.0`, `origin = None`, completing in 1s)
        // must route to active unlocked remote desktop `node-b`, NEVER to `local`.
        router.present(Presentation::ThreadComplete {
            conversation_id: 50,
            turn_id: 500,
            request: "morning brief".to_string(),
            text: "brief body".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(1),
            is_voice: false,
            fast_return_secs: 0.0,
        });
        assert!(matches!(
            rx_b.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { turn_id: Some(500), ref item, .. } if item.body == "brief body")
        ));
        assert!(rx_a.try_recv().is_err());
        assert!(local.take().is_empty());

        // Detached stream from locked origin `node-a` (`fast_return_secs = 0.0`, `elapsed = 1s`)
        // also routes to active unlocked desktop `node-b`, not back to locked `node-a`.
        router.record_turn_origin(51, 501, Some("node-a".to_string()));
        router.present(Presentation::ThreadComplete {
            conversation_id: 51,
            turn_id: 501,
            request: "detached".to_string(),
            text: "detached body".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(1),
            is_voice: false,
            fast_return_secs: 0.0,
        });
        assert!(matches!(
            rx_b.try_recv().unwrap(),
            WsServerFrame::PushEvent { event }
                if matches!(*event, PushEvent::Present { turn_id: Some(501), .. })
        ));
        assert!(rx_a.try_recv().is_err());

        // With `node-b` disconnected and only locked `node-a` online, another proactive
        // brief enters `offline_queue` (NOT `local`), and `DismissThreadQuestion` prunes it.
        reg.unregister("node-b", conn_b).await;
        router.present(Presentation::ThreadComplete {
            conversation_id: 52,
            turn_id: 502,
            request: "brief2".to_string(),
            text: "queued brief".to_string(),
            denied: Vec::new(),
            profile: None,
            project_slug: None,
            widgets: Vec::new(),
            icons: Vec::new(),
            elapsed: Duration::from_secs(1),
            is_voice: false,
            fast_return_secs: 0.0,
        });
        assert!(local.take().is_empty());
        assert_eq!(router.offline_queue_len(), 1);

        router.present(Presentation::DismissThreadQuestion {
            conversation_id: 52,
        });
        assert_eq!(router.offline_queue_len(), 0);
        reg.unregister("node-a", conn_a).await;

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
        let router = MultiHostPresenter::new(local.clone(), Arc::clone(&reg));

        // Online mobile with phone_notify, zero desktop hosts online.
        let (conn_m, mut rx_m) = register_mobile(&reg, &store, "mob-1", true).await;

        // Scheduled ThreadComplete delivers to mobile AND still passes through locally.
        router.record_schedule_turn(10, 100, "Morning Brief".to_string());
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
        assert_eq!(local.take().len(), 1);

        // Non-turn schedule event (e.g. reminder) delivers to mobile.
        router.notify_schedule_event(
            "Reminder: timer-5m".to_string(),
            "Tea is ready".to_string(),
            Urgency::Normal,
        );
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
                    if item.title == "Question" && item.body == "Confirm booking?" && item.kind == NodePresentationKind::Question)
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
                    if item.title == "Request failed" && item.body == "timed out")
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
        });

        // Scheduled event emitted while offline replays on reconnect (earlier ones do NOT duplicate).
        router.notify_schedule_event(
            "Reminder: stretch".to_string(),
            "Stand up!".to_string(),
            Urgency::Normal,
        );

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
