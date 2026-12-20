//! Background streaming, TTS, and schedule control IPC clients over
//! `$XDG_RUNTIME_DIR/hey-computer.sock`.
//!
//! All daemon socket traffic shares one lazily initialized Tokio runtime
//! (`viewer_runtime`) instead of spinning up a fresh runtime and OS threads per
//! request. Live streaming turns throttle Markdown/Syntect rendering to ~20 Hz
//! with a per-stream code-block highlight cache and coalesce chunk delivery into
//! the GLib main loop so the GTK4 UI thread is never flooded.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use gtk4::glib;
use hey_computer::config::Speak as SpeakConfig;
use hey_computer::ipc;
use hey_computer::protocol::{
    InboxMessage, InputSource, PendingQuestion, Reply, Request, StatusNote, ThreadRunState,
    WidgetSpec,
};
use hey_computer::render::{CodeHighlightCache, render_markdown_cached};
use hey_computer::transport::{self, Transport, TransportStream};

use super::loader::load_activated_day_plan_dates;

/// Minimum interval between consecutive full Markdown renders while a response
/// is actively streaming (~20 Hz). The very first chunk renders immediately for
/// zero-latency TTFT.
const STREAM_RENDER_INTERVAL: Duration = Duration::from_millis(50);

static VIEWER_RT: OnceLock<std::result::Result<tokio::runtime::Runtime, String>> = OnceLock::new();

fn viewer_runtime() -> Result<&'static tokio::runtime::Runtime> {
    match VIEWER_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("hc-viewer-rt")
            .enable_all()
            .build()
            .map_err(|e| format!("cannot start viewer IPC runtime: {e}"))
    }) {
        Ok(rt) => Ok(rt),
        Err(msg) => bail!("{msg}"),
    }
}

#[derive(Debug)]
pub enum StreamUiEvent {
    Snapshot {
        conversation_id: u64,
        turn_id: u64,
        status: ThreadRunState,
        request: String,
        profile: Option<String>,
        project_slug: Option<String>,
        markdown: String,
        html: String,
        progress: Option<String>,
        status_notes: Vec<StatusNote>,
        widgets: Vec<WidgetSpec>,
        pending_question: Option<PendingQuestion>,
        queued_messages: Vec<InboxMessage>,
    },
    Started {
        id: u64,
    },
    Progress {
        id: u64,
        status: String,
    },
    StatusNote {
        id: u64,
        note: StatusNote,
    },
    Question {
        id: u64,
        conversation_id: u64,
        question: PendingQuestion,
    },
    QuestionCleared {
        id: u64,
        conversation_id: u64,
        answer: String,
    },
    InboxQueued {
        conversation_id: u64,
        message: InboxMessage,
    },
    Chunk {
        id: u64,
        delta: String,
        html: String,
    },
    Widget {
        id: u64,
        widget: WidgetSpec,
        widgets: Vec<WidgetSpec>,
    },
    Reset {
        id: u64,
    },
    Done {
        id: u64,
        conversation_id: u64,
        markdown: String,
        html: String,
        widgets: Vec<WidgetSpec>,
        denied: Vec<String>,
        profile: Option<String>,
        project_slug: Option<String>,
        status_notes: Vec<StatusNote>,
        duration_ms: u64,
        activated_day_plan_dates: Vec<String>,
    },
    Error {
        id: Option<u64>,
        message: String,
    },
    AttachUnavailable {
        conversation_id: u64,
        message: String,
    },
}

#[derive(Debug)]
pub enum TtsUiEvent {
    Started,
    Finished,
    Error(String),
}

/// Normalize a UI profile string into `Option<String>` for `Request::Ask`.
/// `"auto"` and empty strings mean automatic/default routing (`None`).
pub fn normalize_ask_profile(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        None
    } else {
        Some(trimmed.to_string())
    }
}

struct PendingChunk {
    id: u64,
    delta: String,
    html: String,
}

struct ChunkCoalescer<F> {
    slot: Mutex<Option<PendingChunk>>,
    scheduled: AtomicBool,
    deliver: F,
}

impl<F> ChunkCoalescer<F>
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
}

pub struct AskStreamParams {
    pub socket: PathBuf,
    pub transport: Option<Transport>,
    pub state_dir: Option<PathBuf>,
    pub prompt: String,
    pub profile: Option<String>,
    pub reply_to: Option<u64>,
    pub interrupt: bool,
    pub new_conversation: bool,
    pub project: Option<String>,
}

pub struct AttachStreamParams {
    pub socket: PathBuf,
    pub transport: Option<Transport>,
    pub state_dir: Option<PathBuf>,
    pub conversation_id: u64,
}

/// Send one synchronous RPC over `transport` using the viewer's dedicated Tokio runtime.
pub fn send_rpc_blocking(transport: &Transport, request: &Request) -> Result<Reply> {
    let rt = viewer_runtime()?;
    let t = transport.clone();
    let req = request.clone();
    rt.block_on(async move { t.request(&req).await })
}

#[allow(clippy::too_many_arguments)]
async fn drive_stream_loop<F>(
    mut client: TransportStream,
    coalescer: Arc<ChunkCoalescer<F>>,
    state_dir: Option<PathBuf>,
    active_turn_id: u64,
    mut text_buf: String,
    mut widgets_buf: Vec<WidgetSpec>,
    mut code_cache: CodeHighlightCache,
    mut last_render: Option<Instant>,
    started: Instant,
    is_attach: bool,
    attach_conversation_id: Option<u64>,
) where
    F: Fn(StreamUiEvent) + Send + Sync + 'static,
{
    let mut pending_delta = String::new();
    let mut pending_chunk_id = active_turn_id;
    let mut flush_deadline: Option<tokio::time::Instant> = None;

    loop {
        let reply_opt = match flush_deadline {
            Some(deadline) => {
                tokio::select! {
                    biased;
                    res = client.next(None) => Some(res),
                    _ = tokio::time::sleep_until(deadline) => None,
                }
            }
            None => Some(client.next(None).await),
        };

        let Some(reply_res) = reply_opt else {
            flush_deadline = None;
            if !pending_delta.is_empty() {
                let delta = std::mem::take(&mut pending_delta);
                let html = render_markdown_cached(&text_buf, Some(&mut code_cache));
                last_render = Some(Instant::now());
                coalescer.push_chunk(pending_chunk_id, delta, html);
            }
            continue;
        };

        match reply_res {
            Ok(Reply::Progress { id, status }) => {
                coalescer.send_immediate(StreamUiEvent::Progress { id, status });
            }
            Ok(Reply::StatusNote { id, note }) => {
                coalescer.send_immediate(StreamUiEvent::StatusNote { id, note });
            }
            Ok(Reply::Question {
                id,
                conversation_id,
                question,
            }) => {
                coalescer.send_immediate(StreamUiEvent::Question {
                    id,
                    conversation_id,
                    question,
                });
            }
            Ok(Reply::QuestionCleared {
                id,
                conversation_id,
                answer,
            }) => {
                coalescer.send_immediate(StreamUiEvent::QuestionCleared {
                    id,
                    conversation_id,
                    answer,
                });
            }
            Ok(Reply::InboxQueued {
                conversation_id,
                message,
            }) => {
                coalescer.send_immediate(StreamUiEvent::InboxQueued {
                    conversation_id,
                    message,
                });
            }
            Ok(Reply::Chunk { id, text }) => {
                if text.is_empty() {
                    continue;
                }
                text_buf.push_str(&text);
                pending_delta.push_str(&text);
                pending_chunk_id = id;

                let should_render_now = match last_render {
                    None => true,
                    Some(prev) => prev.elapsed() >= STREAM_RENDER_INTERVAL,
                };
                if should_render_now {
                    flush_deadline = None;
                    let delta = std::mem::take(&mut pending_delta);
                    let html = render_markdown_cached(&text_buf, Some(&mut code_cache));
                    last_render = Some(Instant::now());
                    coalescer.push_chunk(id, delta, html);
                } else if flush_deadline.is_none() {
                    let elapsed = last_render.map_or(Duration::ZERO, |t| t.elapsed());
                    let wait = STREAM_RENDER_INTERVAL.saturating_sub(elapsed);
                    flush_deadline = Some(tokio::time::Instant::now() + wait);
                }
            }
            Ok(Reply::Widget { id, widget }) => {
                widgets_buf.push(widget.clone());
                coalescer.send_immediate(StreamUiEvent::Widget {
                    id,
                    widget,
                    widgets: widgets_buf.clone(),
                });
            }
            Ok(Reply::Reset { id }) => {
                text_buf.clear();
                pending_delta.clear();
                widgets_buf.clear();
                code_cache.clear();
                last_render = None;
                flush_deadline = None;
                coalescer.clear_pending_chunk();
                coalescer.send_immediate(StreamUiEvent::Reset { id });
            }
            Ok(Reply::Answer {
                id,
                text,
                denied,
                widgets,
                conversation_id,
                profile,
                project_slug,
                status_notes,
                ..
            }) => {
                coalescer.clear_pending_chunk();

                let final_md = if text.is_empty() && !text_buf.is_empty() {
                    text_buf
                } else {
                    text
                };
                let final_widgets = if widgets.is_empty() && !widgets_buf.is_empty() {
                    widgets_buf
                } else {
                    widgets
                };
                let final_html = render_markdown_cached(&final_md, Some(&mut code_cache));
                let activated_day_plan_dates = load_activated_day_plan_dates(state_dir.as_deref());
                coalescer.send_immediate(StreamUiEvent::Done {
                    id,
                    conversation_id: conversation_id.unwrap_or(id),
                    markdown: final_md,
                    html: final_html,
                    widgets: final_widgets,
                    denied,
                    profile,
                    project_slug,
                    status_notes,
                    duration_ms: started.elapsed().as_millis() as u64,
                    activated_day_plan_dates,
                });
                break;
            }
            Ok(Reply::Failed {
                id,
                reason,
                message,
            }) => {
                coalescer.clear_pending_chunk();
                let msg = if message.trim().is_empty() {
                    reason.headline().to_string()
                } else {
                    format!("{}: {message}", reason.headline())
                };
                coalescer.send_immediate(StreamUiEvent::Error {
                    id: Some(id),
                    message: msg,
                });
                break;
            }
            Ok(Reply::Error { message }) => {
                coalescer.clear_pending_chunk();
                coalescer.send_immediate(StreamUiEvent::Error {
                    id: Some(active_turn_id),
                    message,
                });
                break;
            }
            Ok(_) => {}
            Err(err) => {
                coalescer.clear_pending_chunk();
                if is_attach && let Some(cid) = attach_conversation_id {
                    coalescer.send_immediate(StreamUiEvent::AttachUnavailable {
                        conversation_id: cid,
                        message: format!("{err:#}"),
                    });
                } else {
                    coalescer.send_immediate(StreamUiEvent::Error {
                        id: Some(active_turn_id),
                        message: format!("{err:#}"),
                    });
                }
                break;
            }
        }
    }
}

pub fn spawn_ask_stream(
    params: AskStreamParams,
    deliver: impl Fn(StreamUiEvent) + Send + Sync + 'static,
) -> Option<tokio::task::AbortHandle> {
    let coalescer = ChunkCoalescer::new(deliver);
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            coalescer.send_immediate(StreamUiEvent::Error {
                id: None,
                message: format!("{err:#}"),
            });
            return None;
        }
    };

    let handle = rt.spawn(async move {
        let effective_transport = params
            .transport
            .unwrap_or_else(|| Transport::LocalSocket(params.socket.clone()));
        let origin = if effective_transport.is_remote() {
            Some(transport::build_origin_context(
                &hey_computer::config::Config::load(None).unwrap_or_default(),
                None,
            ))
        } else {
            None
        };
        let request = Request::Ask {
            text: params.prompt,
            wait: true,
            new: params.new_conversation,
            profile: params.profile,
            suppress_token: None,
            attachments: Vec::new(),
            source: InputSource::Typed,
            reply_to: if params.new_conversation {
                None
            } else {
                params.reply_to
            },
            interrupt: params.interrupt,
            thread_hop: 0,
            stream: true,
            distill: false,
            schedule_id: None,
            // Typed into the viewer by a person; a reply to automated
            // work is moved to the API-key agent by the daemon.
            automated: false,
            project: params.project,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin,
        };

        let started = Instant::now();
        let (accepted_id, client) = match effective_transport.ask_request(&request).await {
            Ok(pair) => pair,
            Err(err) => {
                coalescer.send_immediate(StreamUiEvent::Error {
                    id: None,
                    message: format!("{err:#}"),
                });
                return;
            }
        };

        coalescer.send_immediate(StreamUiEvent::Started { id: accepted_id });

        drive_stream_loop(
            client,
            coalescer,
            params.state_dir,
            accepted_id,
            String::new(),
            Vec::new(),
            CodeHighlightCache::new(),
            None,
            started,
            false,
            None,
        )
        .await;
    });
    Some(handle.abort_handle())
}

pub fn spawn_attach_stream(
    params: AttachStreamParams,
    deliver: impl Fn(StreamUiEvent) + Send + Sync + 'static,
) -> Option<tokio::task::AbortHandle> {
    let coalescer = ChunkCoalescer::new(deliver);
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            coalescer.send_immediate(StreamUiEvent::AttachUnavailable {
                conversation_id: params.conversation_id,
                message: format!("{err:#}"),
            });
            return None;
        }
    };

    let handle = rt.spawn(async move {
        let effective_transport = params
            .transport
            .unwrap_or_else(|| Transport::LocalSocket(params.socket.clone()));
        let started = Instant::now();
        let (snapshot, client) = match effective_transport
            .attach_request(params.conversation_id)
            .await
        {
            Ok(pair) => pair,
            Err(err) => {
                coalescer.send_immediate(StreamUiEvent::AttachUnavailable {
                    conversation_id: params.conversation_id,
                    message: format!("{err:#}"),
                });
                return;
            }
        };

        let Reply::ThreadSnapshot {
            conversation_id,
            turn_id,
            status,
            request,
            profile,
            project_slug,
            text_so_far,
            progress,
            status_notes,
            widgets,
            pending_question,
            queued_messages,
        } = snapshot
        else {
            coalescer.send_immediate(StreamUiEvent::AttachUnavailable {
                conversation_id: params.conversation_id,
                message: "unexpected reply to attach".to_string(),
            });
            return;
        };

        let mut code_cache = CodeHighlightCache::new();
        let (html, last_render) = if text_so_far.is_empty() {
            (String::new(), None)
        } else {
            (
                render_markdown_cached(&text_so_far, Some(&mut code_cache)),
                Some(Instant::now()),
            )
        };

        coalescer.send_immediate(StreamUiEvent::Snapshot {
            conversation_id,
            turn_id,
            status,
            request,
            profile,
            project_slug,
            markdown: text_so_far.clone(),
            html,
            progress,
            status_notes,
            widgets: widgets.clone(),
            pending_question,
            queued_messages,
        });

        drive_stream_loop(
            client,
            coalescer,
            params.state_dir,
            turn_id,
            text_so_far,
            widgets,
            code_cache,
            last_render,
            started,
            true,
            Some(conversation_id),
        )
        .await;
    });
    Some(handle.abort_handle())
}

pub fn send_cancel_thread(
    socket: PathBuf,
    conversation_id: u64,
    deliver: impl FnOnce(Result<Option<u64>>) + 'static,
) {
    send_cancel_thread_with_transport(Transport::LocalSocket(socket), conversation_id, deliver);
}

pub fn send_cancel_thread_with_transport(
    transport: Transport,
    conversation_id: u64,
    deliver: impl FnOnce(Result<Option<u64>>) + 'static,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            glib::MainContext::default().spawn_local(async move {
                deliver(Err(err));
            });
            return;
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.spawn(async move {
        let res = match transport
            .request(&Request::Cancel {
                id: Some(conversation_id),
                keep_coding: false,
            })
            .await
        {
            Ok(Reply::Cancelled { id }) => Ok(id),
            Ok(Reply::Error { message }) => Err(anyhow::anyhow!("{message}")),
            Ok(other) => Err(anyhow::anyhow!("unexpected daemon reply: {other:?}")),
            Err(err) => Err(err),
        };
        let _ = tx.send(res);
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(res) = rx.await {
            deliver(res);
        }
    });
}

pub fn send_answer_question(
    socket: PathBuf,
    conversation_id: u64,
    answer: String,
    deliver: impl FnOnce(Result<()>) + 'static,
) {
    send_answer_question_with_transport(
        Transport::LocalSocket(socket),
        conversation_id,
        answer,
        deliver,
    );
}

pub fn send_answer_question_with_transport(
    transport: Transport,
    conversation_id: u64,
    answer: String,
    deliver: impl FnOnce(Result<()>) + 'static,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            glib::MainContext::default().spawn_local(async move {
                deliver(Err(err));
            });
            return;
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.spawn(async move {
        let res = match transport
            .request(&Request::AnswerQuestion {
                conversation_id,
                answer,
            })
            .await
        {
            Ok(Reply::Ok { .. }) => Ok(()),
            Ok(Reply::Error { message }) => Err(anyhow::anyhow!("{message}")),
            Ok(other) => Err(anyhow::anyhow!("unexpected daemon reply: {other:?}")),
            Err(err) => Err(err),
        };
        let _ = tx.send(res);
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(res) = rx.await {
            deliver(res);
        }
    });
}

pub fn send_queue_prompt(
    socket: PathBuf,
    prompt: String,
    conversation_id: u64,
    profile: Option<String>,
    project: Option<String>,
    deliver: impl FnOnce(Result<u64>) + 'static,
) {
    send_queue_prompt_with_transport(
        Transport::LocalSocket(socket),
        prompt,
        conversation_id,
        profile,
        project,
        deliver,
    );
}

pub fn send_queue_prompt_with_transport(
    transport: Transport,
    prompt: String,
    conversation_id: u64,
    profile: Option<String>,
    project: Option<String>,
    deliver: impl FnOnce(Result<u64>) + 'static,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            glib::MainContext::default().spawn_local(async move {
                deliver(Err(err));
            });
            return;
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.spawn(async move {
        let origin = if transport.is_remote() {
            Some(transport::build_origin_context(
                &hey_computer::config::Config::load(None).unwrap_or_default(),
                None,
            ))
        } else {
            None
        };
        let req = Request::Ask {
            text: prompt,
            wait: false,
            new: false,
            profile,
            suppress_token: None,
            attachments: Vec::new(),
            source: InputSource::Typed,
            reply_to: Some(conversation_id),
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: false,
            project,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin,
        };
        let res = transport.ask_request(&req).await.map(|(id, _)| id);
        let _ = tx.send(res);
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(res) = rx.await {
            deliver(res);
        }
    });
}

/// Stream TTS playback over `hey-computer.sock` (`Request::ReadAloud`) with
/// automatic offline fallback to `present::speak_text_local`.
pub fn spawn_tts_stream(
    socket: Option<PathBuf>,
    speak_config: SpeakConfig,
    text: String,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
    deliver: impl Fn(TtsUiEvent) + Send + Sync + 'static,
) {
    let deliver = Arc::new(deliver);
    let send_ui = |deliver: &Arc<dyn Fn(TtsUiEvent) + Send + Sync>, ev: TtsUiEvent| {
        let cb = Arc::clone(deliver);
        glib::idle_add_once(move || cb(ev));
    };
    let deliver_dyn: Arc<dyn Fn(TtsUiEvent) + Send + Sync> = deliver;

    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            send_ui(&deliver_dyn, TtsUiEvent::Error(format!("{err:#}")));
            return;
        }
    };

    rt.spawn(async move {
        if *cancel_rx.borrow() {
            send_ui(&deliver_dyn, TtsUiEvent::Finished);
            return;
        }

        let mut fallback_offline = socket.is_none();
        if let Some(ref sock_path) = socket {
            let req = Request::ReadAloud { text: text.clone() };
            match ipc::Client::send(sock_path, &req).await {
                Ok(mut client) => {
                    let mut started = false;
                    loop {
                        tokio::select! {
                            biased;
                            res = cancel_rx.changed() => {
                                if res.is_err() || *cancel_rx.borrow() {
                                    // Dropping `client` closes the socket so the daemon
                                    // stops `piper | pw-play` and unpauses ducked media.
                                    drop(client);
                                    send_ui(&deliver_dyn, TtsUiEvent::Finished);
                                    return;
                                }
                            }
                            reply = client.next(None) => {
                                match reply {
                                    Ok(Reply::SpeakStarted { .. }) => {
                                        if !started {
                                            started = true;
                                            send_ui(&deliver_dyn, TtsUiEvent::Started);
                                        }
                                    }
                                    Ok(Reply::SpeakFinished { .. }) => {
                                        send_ui(&deliver_dyn, TtsUiEvent::Finished);
                                        return;
                                    }
                                    Ok(Reply::Error { message }) => {
                                        send_ui(&deliver_dyn, TtsUiEvent::Error(message));
                                        return;
                                    }
                                    Ok(_) => {}
                                    Err(err) => {
                                        if started {
                                            send_ui(&deliver_dyn, TtsUiEvent::Finished);
                                        } else {
                                            send_ui(&deliver_dyn, TtsUiEvent::Error(format!("{err:#}")));
                                        }
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    if err.downcast_ref::<ipc::NotRunning>().is_some() {
                        fallback_offline = true;
                    } else {
                        send_ui(&deliver_dyn, TtsUiEvent::Error(format!("{err:#}")));
                        return;
                    }
                }
            }
        }

        if fallback_offline {
            send_ui(&deliver_dyn, TtsUiEvent::Started);
            match hey_computer::present::speak_text_local(&speak_config, text, cancel_rx).await {
                Ok(_) => send_ui(&deliver_dyn, TtsUiEvent::Finished),
                Err(err) => send_ui(&deliver_dyn, TtsUiEvent::Error(format!("{err:#}"))),
            }
        }
    });
}

/// Query currently running schedule IDs from the daemon (gracefully returning
/// an empty set when the daemon is offline or slow).
pub fn query_running_schedule_ids(socket: Option<&Path>) -> HashSet<u64> {
    let t = socket.map(|p| Transport::LocalSocket(p.to_path_buf()));
    query_running_schedule_ids_with_transport(t.as_ref())
}

pub fn query_running_schedule_ids_with_transport(transport: Option<&Transport>) -> HashSet<u64> {
    let Some(transport) = transport else {
        return HashSet::new();
    };
    let Ok(rt) = viewer_runtime() else {
        return HashSet::new();
    };
    let t = transport.clone();
    let timeout_ms = if t.is_remote() { 1500 } else { 250 };
    rt.block_on(async move {
        let req_fut = t.request(&Request::Status);
        let Ok(Ok(Reply::Status(status))) =
            tokio::time::timeout(Duration::from_millis(timeout_ms), req_fut).await
        else {
            return HashSet::new();
        };
        status.running_schedules.into_iter().collect()
    })
}

/// Send `Request::ScheduleRun` to the daemon.
pub fn send_schedule_run(socket: Option<&Path>, target: &str) -> Result<String> {
    let t = socket.map(|p| Transport::LocalSocket(p.to_path_buf()));
    send_schedule_run_with_transport(t.as_ref(), target)
}

pub fn send_schedule_run_with_transport(
    transport: Option<&Transport>,
    target: &str,
) -> Result<String> {
    let Some(transport) = transport else {
        bail!("No daemon transport configured");
    };
    let rt = viewer_runtime()?;
    let t = transport.clone();
    let target = target.to_string();
    rt.block_on(async move {
        match t.request(&Request::ScheduleRun { target }).await? {
            Reply::Ok { message } => Ok(message),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected daemon reply: {other:?}"),
        }
    })
}

fn send_fire_and_forget_request(socket: Option<&Path>, request: Request) {
    let Some(path) = socket else {
        return;
    };
    let Ok(rt) = viewer_runtime() else {
        return;
    };
    rt.block_on(async move {
        let _ =
            tokio::time::timeout(Duration::from_millis(400), ipc::request(path, &request)).await;
    });
}

/// Best-effort `Request::ScheduleReload` to wake the daemon scheduler after
/// pausing, resuming, or removing a schedule in `history.db`.
pub fn send_schedule_reload_best_effort(socket: Option<&Path>) {
    send_fire_and_forget_request(socket, Request::ScheduleReload);
}

/// Best-effort `Request::MemoryReload` to refresh `AGENTS.md` and clear any
/// active follow-up conversation after editing durable memory.
pub fn send_memory_reload_best_effort(socket: Option<&Path>) {
    send_fire_and_forget_request(socket, Request::MemoryReload);
}

/// Best-effort `Request::ProjectsReload` to rescan vault project hubs and
/// refresh the daemon's in-memory project index after edits.
pub fn send_projects_reload_best_effort(socket: Option<&Path>) {
    send_fire_and_forget_request(socket, Request::ProjectsReload);
}

/// Send `Request::TagConversationProject` to atomically tag (or clear)
/// `project_slug` across all turns of a conversation.
pub fn tag_conversation_project_with_transport(
    transport: Option<&Transport>,
    conversation_id: u64,
    project_slug: Option<String>,
) -> Result<String> {
    let Some(transport) = transport else {
        bail!("No daemon transport configured");
    };
    let rt = viewer_runtime()?;
    let t = transport.clone();
    rt.block_on(async move {
        let req = Request::TagConversationProject {
            conversation_id: Some(conversation_id),
            project_slug,
        };
        match t.request(&req).await? {
            Reply::Ok { message } => Ok(message),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected daemon reply: {other:?}"),
        }
    })
}

/// Send an orchestrated coding-CLI control request (`CodingTakeover` /
/// `CodingHandback` / etc.) to the daemon.
pub fn coding_action_with_transport(
    transport: Option<&Transport>,
    req: Request,
) -> Result<serde_json::Value> {
    let Some(transport) = transport else {
        bail!("No daemon transport configured");
    };
    let rt = viewer_runtime()?;
    let t = transport.clone();
    rt.block_on(async move {
        match t.request(&req).await? {
            Reply::CodingResult { payload } => Ok(payload),
            Reply::Ok { message } => Ok(serde_json::json!({ "ok": true, "message": message })),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected daemon reply: {other:?}"),
        }
    })
}
