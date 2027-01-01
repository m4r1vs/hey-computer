//! GTK4/GLib main-loop adapter over [`hey_computer::viewer_core::stream`].
//!
//! Coalesces live streaming Markdown chunks onto the GLib main loop via
//! `glib::idle_add_once` and marshals one-shot daemon RPC completions back onto
//! `glib::MainContext::default()` so `!Send` GTK widgets/state can be updated
//! safely without blocking the UI thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use gtk4::glib;
use hey_computer::config::Speak as SpeakConfig;
use hey_computer::transport::Transport;

pub use hey_computer::viewer_core::stream::*;

struct PendingChunk {
    id: u64,
    delta: String,
    html: String,
}

struct GlibChunkCoalescer<F> {
    slot: Mutex<Option<PendingChunk>>,
    scheduled: AtomicBool,
    deliver: F,
}

impl<F> GlibChunkCoalescer<F>
where
    F: Fn(StreamUiEvent) + Send + Sync + 'static,
{
    fn new(deliver: F) -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(None),
            scheduled: AtomicBool::new(false),
            deliver,
        })
    }

    fn push_chunk(self: &Arc<Self>, id: u64, delta: String, html: String) {
        {
            let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_mut() {
                Some(existing) if existing.id == id => {
                    existing.delta.push_str(&delta);
                    existing.html = html;
                }
                _ => {
                    *guard = Some(PendingChunk { id, delta, html });
                }
            }
        }
        if !self.scheduled.swap(true, Ordering::AcqRel) {
            let this = Arc::clone(self);
            glib::idle_add_once(move || {
                this.scheduled.store(false, Ordering::Release);
                let taken = {
                    let mut guard = this.slot.lock().unwrap_or_else(|e| e.into_inner());
                    guard.take()
                };
                if let Some(chunk) = taken {
                    (this.deliver)(StreamUiEvent::Chunk {
                        id: chunk.id,
                        delta: chunk.delta,
                        html: chunk.html,
                        // The bridge of the macOS app alone makes them.
                        segments: None,
                    });
                }
            });
        }
    }

    fn clear_pending_chunk(&self) {
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        guard.take();
    }

    fn send_immediate(self: &Arc<Self>, event: StreamUiEvent) {
        let this = Arc::clone(self);
        glib::idle_add_once(move || {
            (this.deliver)(event);
        });
    }

    fn into_sink(self: Arc<Self>) -> Arc<dyn Fn(StreamUiEvent) + Send + Sync> {
        Arc::new(move |event| match event {
            StreamUiEvent::Chunk {
                id, delta, html, ..
            } => self.push_chunk(id, delta, html),
            ev @ (StreamUiEvent::Reset { .. }
            | StreamUiEvent::Done { .. }
            | StreamUiEvent::Error { .. }
            | StreamUiEvent::AttachUnavailable { .. }) => {
                self.clear_pending_chunk();
                self.send_immediate(ev);
            }
            other => self.send_immediate(other),
        })
    }
}

pub fn spawn_ask_stream(
    params: AskStreamParams,
    deliver: impl Fn(StreamUiEvent) + Send + Sync + 'static,
) -> Option<tokio::task::AbortHandle> {
    let sink = GlibChunkCoalescer::new(deliver).into_sink();
    spawn_ask_stream_with_sink(params, sink)
}

pub fn spawn_attach_stream(
    params: AttachStreamParams,
    deliver: impl Fn(StreamUiEvent) + Send + Sync + 'static,
) -> Option<tokio::task::AbortHandle> {
    let sink = GlibChunkCoalescer::new(deliver).into_sink();
    spawn_attach_stream_with_sink(params, sink)
}

/// Follow the turn that a control of a card started.
pub fn follow_started_turn(
    turn: StartedTurn,
    state_dir: Option<PathBuf>,
    deliver: impl Fn(StreamUiEvent) + Send + Sync + 'static,
) -> Option<tokio::task::AbortHandle> {
    turn.follow(state_dir, GlibChunkCoalescer::new(deliver).into_sink())
}

pub fn send_card_action(
    transport: Transport,
    press: CardPress,
    deliver: impl FnOnce(CardActionReply) + 'static,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send_card_action_with_callback(transport, press, move |reply| {
        let _ = tx.send(reply);
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(reply) = rx.await {
            deliver(reply);
        }
    });
}

pub fn send_cancel_thread_with_transport(
    transport: Transport,
    conversation_id: u64,
    deliver: impl FnOnce(Result<Option<u64>>) + 'static,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send_cancel_thread_with_callback(transport, conversation_id, move |res| {
        let _ = tx.send(res);
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(res) = rx.await {
            deliver(res);
        }
    });
}

pub fn send_answer_question_with_transport(
    transport: Transport,
    conversation_id: u64,
    answer: String,
    deliver: impl FnOnce(Result<()>) + 'static,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send_answer_question_with_callback(transport, conversation_id, answer, move |res| {
        let _ = tx.send(res);
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(res) = rx.await {
            deliver(res);
        }
    });
}

pub fn send_queue_prompt_with_transport(
    transport: Transport,
    prompt: String,
    conversation_id: u64,
    profile: Option<String>,
    project: Option<String>,
    interrupt: bool,
    deliver: impl FnOnce(Result<u64>) + 'static,
) {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send_queue_prompt_with_callback(
        transport,
        prompt,
        conversation_id,
        profile,
        project,
        interrupt,
        move |res| {
            let _ = tx.send(res);
        },
    );
    glib::MainContext::default().spawn_local(async move {
        if let Ok(res) = rx.await {
            deliver(res);
        }
    });
}

/// Stream TTS playback over `hey-computer.sock` (`Request::ReadAloud`) with
/// automatic offline fallback to `present::speak_text_local`, dispatching UI
/// events onto the GLib main loop.
pub fn spawn_tts_stream(
    socket: Option<PathBuf>,
    speak_config: SpeakConfig,
    text: String,
    cancel_rx: tokio::sync::watch::Receiver<bool>,
    deliver: impl Fn(TtsUiEvent) + Send + Sync + 'static,
) {
    let deliver = Arc::new(deliver);
    let sink: Arc<dyn Fn(TtsUiEvent) + Send + Sync> = Arc::new(move |ev| {
        let cb = Arc::clone(&deliver);
        glib::idle_add_once(move || cb(ev));
    });
    spawn_tts_stream_with_sink(socket, speak_config, text, cancel_rx, sink);
}
