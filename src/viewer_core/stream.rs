//! Background streaming, TTS, and schedule control IPC clients over
//! `$XDG_RUNTIME_DIR/hey-computer.sock` or a remote [`Transport`].
//!
//! All daemon traffic shares one lazily initialized Tokio runtime
//! ([`viewer_runtime`]) instead of spinning up a fresh runtime and OS threads
//! per request. Live streaming turns throttle Markdown/Syntect rendering to
//! ~20 Hz with a per-stream [`AnswerRenderer`] and deliver UI events to a
//! UI-toolkit-agnostic callback sink (`Arc<dyn Fn(...) + Send + Sync>`).

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::Speak as SpeakConfig;
use crate::ipc;
use crate::protocol::{
    ActiveThreadSummary, Base64Data, InboxMessage, InputSource, PendingQuestion, Reply, Request,
    StatusNote, Taken, ThreadRunState, TurnWidget, WidgetActionOutcome, WidgetActionRefusal,
    WidgetPictureOutcome, WidgetSpec,
};
use crate::transport::{self, Transport, TransportStream};
use crate::viewer_core::loader::load_activated_day_plan_dates;
use crate::viewer_core::segments::{AnswerRenderer, AnswerSegment};
use crate::widget::Values;

/// Minimum interval between consecutive full Markdown renders while a response
/// is actively streaming (~20 Hz). The very first chunk renders immediately for
/// zero-latency TTFT.
const STREAM_RENDER_INTERVAL: Duration = Duration::from_millis(50);

static VIEWER_RT: OnceLock<std::result::Result<tokio::runtime::Runtime, String>> = OnceLock::new();

/// Access the lazily initialized multi-threaded Tokio runtime shared across all
/// viewer streaming and RPC calls.
pub fn viewer_runtime() -> Result<&'static tokio::runtime::Runtime> {
    match VIEWER_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("hc-viewer-rt")
            .enable_all()
            .build()
            .map_err(|e| {
                format!(
                    "cannot start {} IPC runtime: {e}",
                    crate::copy::shared().brand.app
                )
            })
    }) {
        Ok(rt) => Ok(rt),
        Err(msg) => bail!("{msg}"),
    }
}

/// Each `segments` has all of the answer so far with all of its cards, or is
/// `None` when they are off ([`crate::viewer_core::segments`]).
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
        segments: Option<Vec<AnswerSegment>>,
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
        taken: Option<Taken>,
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
        segments: Option<Vec<AnswerSegment>>,
    },
    Widget {
        id: u64,
        widget: WidgetSpec,
        widgets: Vec<WidgetSpec>,
        segments: Option<Vec<AnswerSegment>>,
    },
    /// What the control that started this turn has done.
    CardAction(CardActionResult),
    Reset {
        id: u64,
    },
    Done {
        id: u64,
        conversation_id: u64,
        markdown: String,
        html: String,
        segments: Option<Vec<AnswerSegment>>,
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
        /// The stream broke off before the daemon said how the turn ended, so
        /// the turn may go on. Without an `id`, nothing has said whether the
        /// daemon took the request.
        connection_lost: bool,
    },
    AttachUnavailable {
        conversation_id: u64,
        message: String,
        /// As in `Error`. `false` when no snapshot has come.
        connection_lost: bool,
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

/// A picture of the owner's vault that a card shows, by the card.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CardPictureRequest {
    #[serde(alias = "turnId")]
    pub turn_id: u64,
    #[serde(alias = "widgetId")]
    pub widget_id: String,
    pub rev: String,
    /// Of the picture that the app has already.
    #[serde(default)]
    pub etag: Option<String>,
}

/// What the app gets for it. Without a picture there is only the outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardPicture {
    pub outcome: WidgetPictureOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_base64: Option<Base64Data>,
}

/// A photo is up to 14 MB, and the line behind the socket of a workstation can
/// be a slow one. The request has a connection of its own and holds up nothing.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(180);

pub async fn card_picture(
    transport: &Transport,
    wanted: CardPictureRequest,
) -> Result<CardPicture> {
    let request = Request::WidgetPicture {
        turn_id: wanted.turn_id,
        widget_id: wanted.widget_id,
        rev: wanted.rev,
        etag: wanted.etag,
    };
    let reply = match transport {
        Transport::LocalSocket(_) | Transport::NodeProxySocket(_) => {
            let mut stream = transport.send(&request).await?;
            stream.next(Some(PICTURE_TIMEOUT)).await?
        }
        // Its limit is longer still.
        Transport::Remote(_) => transport.request(&request).await?,
    };
    match reply {
        Reply::WidgetPicture {
            outcome,
            etag,
            mime,
            data_base64,
        } => Ok(CardPicture {
            outcome,
            etag,
            mime,
            data_base64,
        }),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply: {}", other.kind_name()),
    }
}

/// The pictures that this app had last. Each is asked for again when it is
/// shown again, as another photo can have taken the place of the file, but only
/// one that has changed is sent again.
#[derive(Default)]
pub struct CardPictures(Mutex<VecDeque<(CardPictureRequest, PictureSlot)>>);

/// Locked while its picture is asked for, so that a card that is there twice
/// waits for the first answer and does not get the whole file again.
type PictureSlot = Arc<tokio::sync::Mutex<Option<KeptPicture>>>;

#[derive(Clone)]
struct KeptPicture {
    etag: Option<String>,
    mime: String,
    bytes: Arc<[u8]>,
}

impl CardPictures {
    /// One can be 14 MB.
    const KEPT: usize = 6;

    /// The type and the bytes of [`card_picture`].
    pub async fn get(
        &self,
        transport: &Transport,
        mut wanted: CardPictureRequest,
    ) -> Result<(String, Arc<[u8]>)> {
        wanted.etag = None;
        let slot = self.slot(&wanted);
        let mut kept = slot.lock().await;
        wanted.etag = kept.as_ref().and_then(|kept| kept.etag.clone());
        let sent = card_picture(transport, wanted).await?;
        let picture = match (sent.outcome, sent.mime, sent.data_base64, kept.as_ref()) {
            (WidgetPictureOutcome::Sent, Some(mime), Some(data), _) => KeptPicture {
                etag: sent.etag,
                mime,
                bytes: crate::browser::base64_decode(&data.0)?.into(),
            },
            (WidgetPictureOutcome::Unchanged, _, _, Some(kept)) => kept.clone(),
            _ => bail!("the card has no picture"),
        };
        *kept = Some(picture.clone());
        Ok((picture.mime, picture.bytes))
    }

    /// The place of `wanted`, which is then the last one to go.
    fn slot(&self, wanted: &CardPictureRequest) -> PictureSlot {
        let mut slots = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let slot = slots
            .iter()
            .position(|(of, _)| of == wanted)
            .and_then(|at| slots.remove(at))
            .map(|(_, slot)| slot)
            .unwrap_or_default();
        slots.push_back((wanted.clone(), Arc::clone(&slot)));
        if slots.len() > Self::KEPT {
            slots.pop_front();
        }
        slot
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive_stream_loop(
    mut client: TransportStream,
    on_event: Arc<dyn Fn(StreamUiEvent) + Send + Sync>,
    state_dir: Option<PathBuf>,
    active_turn_id: u64,
    mut text_buf: String,
    mut widgets_buf: Vec<WidgetSpec>,
    mut answer: AnswerRenderer,
    mut last_render: Option<Instant>,
    started: Instant,
    is_attach: bool,
    attach_conversation_id: Option<u64>,
) {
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
                let html = answer.render_growing(&text_buf);
                last_render = Some(Instant::now());
                on_event(StreamUiEvent::Chunk {
                    id: pending_chunk_id,
                    delta,
                    html,
                    segments: answer.segments(&widgets_buf),
                });
            }
            continue;
        };

        match reply_res {
            Ok(Reply::Progress { id, status, taken }) => {
                on_event(StreamUiEvent::Progress { id, status, taken });
            }
            Ok(Reply::StatusNote { id, note }) => {
                on_event(StreamUiEvent::StatusNote { id, note });
            }
            Ok(Reply::Question {
                id,
                conversation_id,
                question,
            }) => {
                on_event(StreamUiEvent::Question {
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
                on_event(StreamUiEvent::QuestionCleared {
                    id,
                    conversation_id,
                    answer,
                });
            }
            Ok(Reply::InboxQueued {
                conversation_id,
                message,
            }) => {
                on_event(StreamUiEvent::InboxQueued {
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
                    let html = answer.render_growing(&text_buf);
                    last_render = Some(Instant::now());
                    on_event(StreamUiEvent::Chunk {
                        id,
                        delta,
                        html,
                        segments: answer.segments(&widgets_buf),
                    });
                } else if flush_deadline.is_none() {
                    let elapsed = last_render.map_or(Duration::ZERO, |t| t.elapsed());
                    let wait = STREAM_RENDER_INTERVAL.saturating_sub(elapsed);
                    flush_deadline = Some(tokio::time::Instant::now() + wait);
                }
            }
            Ok(Reply::Widget { id, widget }) => {
                widgets_buf.push(widget.clone());
                on_event(StreamUiEvent::Widget {
                    id,
                    widget,
                    widgets: widgets_buf.clone(),
                    segments: answer.segments(&widgets_buf),
                });
            }
            Ok(Reply::WidgetActionResult {
                action_id,
                outcome,
                message,
                widgets,
                ..
            }) => {
                on_event(StreamUiEvent::CardAction(CardActionResult {
                    action_id,
                    outcome,
                    settled: true,
                    message,
                    widgets,
                }));
            }
            Ok(Reply::Reset { id }) => {
                text_buf.clear();
                pending_delta.clear();
                widgets_buf.clear();
                answer.clear();
                last_render = None;
                flush_deadline = None;
                on_event(StreamUiEvent::Reset { id });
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
                let final_html = answer.render(&final_md);
                let activated_day_plan_dates = load_activated_day_plan_dates(state_dir.as_deref());
                on_event(StreamUiEvent::Done {
                    id,
                    conversation_id: conversation_id.unwrap_or(id),
                    markdown: final_md,
                    html: final_html,
                    segments: answer.segments(&final_widgets),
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
                let msg = if message.trim().is_empty() {
                    reason.headline().to_string()
                } else {
                    format!("{}: {message}", reason.headline())
                };
                on_event(StreamUiEvent::Error {
                    id: Some(id),
                    message: msg,
                    connection_lost: false,
                });
                break;
            }
            // The daemon ends a turn with `Answer` or `Failed`. This comes from
            // what is between: a host node that has lost the server.
            Ok(Reply::Error { message }) => {
                on_event(StreamUiEvent::Error {
                    id: Some(active_turn_id),
                    message,
                    connection_lost: true,
                });
                break;
            }
            Ok(_) => {}
            Err(err) => {
                if is_attach && let Some(cid) = attach_conversation_id {
                    on_event(StreamUiEvent::AttachUnavailable {
                        conversation_id: cid,
                        message: format!("{err:#}"),
                        connection_lost: true,
                    });
                } else {
                    on_event(StreamUiEvent::Error {
                        id: Some(active_turn_id),
                        message: format!("{err:#}"),
                        connection_lost: true,
                    });
                }
                break;
            }
        }
    }
}

/// Spawn a streaming `Request::Ask` turn on the shared viewer Tokio runtime,
/// delivering ~20 Hz throttled [`StreamUiEvent`] updates to `on_event`.
pub fn spawn_ask_stream_with_sink(
    params: AskStreamParams,
    on_event: Arc<dyn Fn(StreamUiEvent) + Send + Sync>,
) -> Option<tokio::task::AbortHandle> {
    spawn_ask_stream_from(InputSource::Typed, params, on_event)
}

/// As [`spawn_ask_stream_with_sink`], for a prompt that may have been spoken.
pub fn spawn_ask_stream_from(
    source: InputSource,
    params: AskStreamParams,
    on_event: Arc<dyn Fn(StreamUiEvent) + Send + Sync>,
) -> Option<tokio::task::AbortHandle> {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_event(StreamUiEvent::Error {
                id: None,
                message: format!("{err:#}"),
                connection_lost: false,
            });
            return None;
        }
    };

    let handle = rt.spawn(async move {
        let effective_transport = params
            .transport
            .unwrap_or_else(|| Transport::LocalSocket(params.socket.clone()));
        let origin = if effective_transport.is_direct_remote() {
            Some(transport::build_origin_context(
                &crate::config::Config::load(None).unwrap_or_default(),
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
            source,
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
                on_event(StreamUiEvent::Error {
                    id: None,
                    message: format!("{err:#}"),
                    connection_lost: err.is::<crate::ipc::Unanswered>(),
                });
                return;
            }
        };

        on_event(StreamUiEvent::Started { id: accepted_id });

        drive_stream_loop(
            client,
            on_event,
            params.state_dir,
            accepted_id,
            String::new(),
            Vec::new(),
            AnswerRenderer::new(),
            None,
            started,
            false,
            None,
        )
        .await;
    });
    Some(handle.abort_handle())
}

/// Spawn a live attach stream (`Request::Attach`) for `params.conversation_id`
/// on the shared viewer Tokio runtime, delivering [`StreamUiEvent`] updates to `on_event`.
pub fn spawn_attach_stream_with_sink(
    params: AttachStreamParams,
    on_event: Arc<dyn Fn(StreamUiEvent) + Send + Sync>,
) -> Option<tokio::task::AbortHandle> {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_event(StreamUiEvent::AttachUnavailable {
                conversation_id: params.conversation_id,
                message: format!("{err:#}"),
                connection_lost: false,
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
                on_event(StreamUiEvent::AttachUnavailable {
                    conversation_id: params.conversation_id,
                    message: format!("{err:#}"),
                    connection_lost: false,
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
            on_event(StreamUiEvent::AttachUnavailable {
                conversation_id: params.conversation_id,
                message: "unexpected reply to attach".to_string(),
                connection_lost: false,
            });
            return;
        };

        let mut answer = AnswerRenderer::new();
        let (html, last_render) = if text_so_far.is_empty() {
            (String::new(), None)
        } else {
            (answer.render_growing(&text_so_far), Some(Instant::now()))
        };

        on_event(StreamUiEvent::Snapshot {
            conversation_id,
            turn_id,
            status,
            request,
            profile,
            project_slug,
            markdown: text_so_far.clone(),
            html,
            segments: answer.segments(&widgets),
            progress,
            status_notes,
            widgets: widgets.clone(),
            pending_question,
            queued_messages,
        });

        drive_stream_loop(
            client,
            on_event,
            params.state_dir,
            turn_id,
            text_so_far,
            widgets,
            answer,
            last_render,
            started,
            true,
            Some(conversation_id),
        )
        .await;
    });
    Some(handle.abort_handle())
}

/// Async helper to cancel an active conversation turn via `transport`.
/// A person used a control of a card that the daemon acts on, as the page says it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardPress {
    pub turn_id: u64,
    pub widget_id: String,
    pub rev: String,
    pub control: String,
    #[serde(default)]
    pub values: Values,
    pub action_id: String,
}

/// What became of a [`CardPress`]. Pages get it as it is, with
/// `"type": "card_action"`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardActionResult {
    pub action_id: String,
    pub outcome: WidgetActionOutcome,
    /// Whether the daemon is through with it. If not, the same press may still
    /// be under way or done, and has to be sent with the same `action_id`.
    pub settled: bool,
    /// For the person, or empty.
    pub message: String,
    /// Cards that take the place of those with the same turn and id.
    pub widgets: Vec<TurnWidget>,
}

pub enum CardActionReply {
    Ended(CardActionResult),
    Started(StartedTurn),
}

/// The turn that a control started. Whoever drops it leaves the turn to the
/// daemon, as if the window had been closed.
pub struct StartedTurn {
    pub id: u64,
    client: TransportStream,
    started: Instant,
}

impl StartedTurn {
    /// Deliver the rest of the turn like that of a prompt, without its
    /// [`StreamUiEvent::Started`].
    pub fn follow(
        self,
        state_dir: Option<PathBuf>,
        on_event: Arc<dyn Fn(StreamUiEvent) + Send + Sync>,
    ) -> Option<tokio::task::AbortHandle> {
        let rt = viewer_runtime().ok()?;
        let turn = drive_stream_loop(
            self.client,
            on_event,
            state_dir,
            self.id,
            String::new(),
            Vec::new(),
            AnswerRenderer::new(),
            None,
            self.started,
            false,
            None,
        );
        Some(rt.spawn(turn).abort_handle())
    }
}

/// Lights and files can take longer than the start of a turn.
const CARD_ACTION_TIMEOUT: Duration = Duration::from_secs(30);

async fn send_card_action(transport: &Transport, press: CardPress) -> Result<CardActionReply> {
    let started = Instant::now();
    let mut client = transport
        .send(&Request::WidgetAction {
            turn_id: press.turn_id,
            widget_id: press.widget_id,
            rev: press.rev,
            control: press.control,
            values: press.values,
            action_id: press.action_id,
        })
        .await?;
    match client.next(Some(CARD_ACTION_TIMEOUT)).await? {
        Reply::Accepted { id } => Ok(CardActionReply::Started(StartedTurn {
            id,
            client,
            started,
        })),
        Reply::WidgetActionResult {
            action_id,
            outcome,
            reason,
            message,
            widgets,
            ..
        } => Ok(CardActionReply::Ended(CardActionResult {
            action_id,
            outcome,
            settled: reason != Some(WidgetActionRefusal::Busy),
            message,
            widgets,
        })),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected reply: {}", other.kind_name()),
    }
}

/// Send a [`CardPress`]. `on_reply` is always called, once.
pub fn send_card_action_with_callback(
    transport: Transport,
    press: CardPress,
    on_reply: impl FnOnce(CardActionReply) + Send + 'static,
) {
    let action_id = press.action_id.clone();
    let failed = |message: String| {
        CardActionReply::Ended(CardActionResult {
            action_id,
            outcome: WidgetActionOutcome::Failed,
            settled: false,
            message,
            widgets: Vec::new(),
        })
    };
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => return on_reply(failed(format!("{err:#}"))),
    };
    rt.spawn(async move {
        let reply = send_card_action(&transport, press).await;
        on_reply(reply.unwrap_or_else(|err| failed(format!("{err:#}"))));
    });
}

pub async fn cancel_thread_async(
    transport: &Transport,
    conversation_id: u64,
) -> Result<Option<u64>> {
    match transport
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
    }
}

/// Send `Request::Cancel` on the shared Tokio runtime and invoke `on_done` with the result.
pub fn send_cancel_thread_with_callback(
    transport: Transport,
    conversation_id: u64,
    on_done: impl FnOnce(Result<Option<u64>>) + Send + 'static,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_done(Err(err));
            return;
        }
    };
    rt.spawn(async move {
        let res = cancel_thread_async(&transport, conversation_id).await;
        on_done(res);
    });
}

/// Async helper to answer a pending interactive question via `transport`.
pub async fn answer_question_async(
    transport: &Transport,
    conversation_id: u64,
    answer: String,
) -> Result<()> {
    match transport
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
    }
}

/// Send `Request::AnswerQuestion` on the shared Tokio runtime and invoke `on_done`.
pub fn send_answer_question_with_callback(
    transport: Transport,
    conversation_id: u64,
    answer: String,
    on_done: impl FnOnce(Result<()>) + Send + 'static,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_done(Err(err));
            return;
        }
    };
    rt.spawn(async move {
        let res = answer_question_async(&transport, conversation_id, answer).await;
        on_done(res);
    });
}

/// Tell the daemon that a person has turn `turn_id` on the screen.
pub async fn turn_seen_async(transport: &Transport, turn_id: u64) -> Result<()> {
    match transport.request(&Request::TurnSeen { id: turn_id }).await {
        Ok(Reply::Ok { .. }) => Ok(()),
        Ok(Reply::Error { message }) => Err(anyhow::anyhow!("{message}")),
        Ok(other) => Err(anyhow::anyhow!("unexpected daemon reply: {other:?}")),
        Err(err) => Err(err),
    }
}

/// Send `Request::TurnSeen` on the shared Tokio runtime. Nobody waits for it:
/// a mark that stays is taken away the next time the conversation is opened.
pub fn send_turn_seen(transport: Transport, turn_id: u64) {
    match viewer_runtime() {
        Ok(rt) => {
            rt.spawn(async move {
                if let Err(err) = turn_seen_async(&transport, turn_id).await {
                    tracing::debug!("cannot mark turn {turn_id} as seen: {err:#}");
                }
            });
        }
        Err(err) => tracing::debug!("cannot mark turn {turn_id} as seen: {err:#}"),
    }
}

/// Async helper to queue a follow-up prompt onto an active conversation via `transport`.
pub async fn queue_prompt_async(
    transport: &Transport,
    prompt: String,
    conversation_id: u64,
    profile: Option<String>,
    project: Option<String>,
) -> Result<u64> {
    let origin = if transport.is_direct_remote() {
        Some(transport::build_origin_context(
            &crate::config::Config::load(None).unwrap_or_default(),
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
    transport.ask_request(&req).await.map(|(id, _)| id)
}

/// Queue a follow-up prompt on the shared Tokio runtime and invoke `on_done`.
pub fn send_queue_prompt_with_callback(
    transport: Transport,
    prompt: String,
    conversation_id: u64,
    profile: Option<String>,
    project: Option<String>,
    on_done: impl FnOnce(Result<u64>) + Send + 'static,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_done(Err(err));
            return;
        }
    };
    rt.spawn(async move {
        let res = queue_prompt_async(&transport, prompt, conversation_id, profile, project).await;
        on_done(res);
    });
}

/// Async helper to trigger `Request::ScheduleRun` via `transport`.
pub async fn schedule_run_async(transport: &Transport, target: String) -> Result<String> {
    match transport.request(&Request::ScheduleRun { target }).await? {
        Reply::Ok { message } => Ok(message),
        Reply::Error { message } => bail!("{message}"),
        other => bail!("unexpected daemon reply: {other:?}"),
    }
}

/// Trigger `Request::ScheduleRun` on the shared Tokio runtime and invoke `on_done`.
pub fn send_schedule_run_with_callback(
    transport: Option<Transport>,
    target: String,
    on_done: impl FnOnce(Result<String>) + Send + 'static,
) {
    let Some(transport) = transport else {
        on_done(Err(anyhow::anyhow!("No daemon transport configured")));
        return;
    };
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_done(Err(err));
            return;
        }
    };
    rt.spawn(async move {
        let res = schedule_run_async(&transport, target).await;
        on_done(res);
    });
}

/// Stream TTS playback over `hey-computer.sock` (`Request::ReadAloud`) with
/// automatic offline fallback to `present::speak_text_local`, delivering
/// [`TtsUiEvent`] updates to `on_event`.
pub fn spawn_tts_stream_with_sink(
    socket: Option<PathBuf>,
    speak_config: SpeakConfig,
    text: String,
    mut cancel_rx: tokio::sync::watch::Receiver<bool>,
    on_event: Arc<dyn Fn(TtsUiEvent) + Send + Sync>,
) {
    let rt = match viewer_runtime() {
        Ok(rt) => rt,
        Err(err) => {
            on_event(TtsUiEvent::Error(format!("{err:#}")));
            return;
        }
    };

    rt.spawn(async move {
        if *cancel_rx.borrow() {
            on_event(TtsUiEvent::Finished);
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
                                    on_event(TtsUiEvent::Finished);
                                    return;
                                }
                            }
                            reply = client.next(None) => {
                                match reply {
                                    Ok(Reply::SpeakStarted { .. }) => {
                                        if !started {
                                            started = true;
                                            on_event(TtsUiEvent::Started);
                                        }
                                    }
                                    Ok(Reply::SpeakFinished { .. }) => {
                                        on_event(TtsUiEvent::Finished);
                                        return;
                                    }
                                    Ok(Reply::Error { message }) => {
                                        on_event(TtsUiEvent::Error(message));
                                        return;
                                    }
                                    Ok(_) => {}
                                    Err(err) => {
                                        if started {
                                            on_event(TtsUiEvent::Finished);
                                        } else {
                                            on_event(TtsUiEvent::Error(format!("{err:#}")));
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
                        on_event(TtsUiEvent::Error(format!("{err:#}")));
                        return;
                    }
                }
            }
        }

        if fallback_offline {
            on_event(TtsUiEvent::Started);
            match crate::present::speak_text_local(&speak_config, text, cancel_rx).await {
                Ok(_) => on_event(TtsUiEvent::Finished),
                Err(err) => on_event(TtsUiEvent::Error(format!("{err:#}"))),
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

/// Query live active thread states from the daemon over `transport` (used to
/// overlay transient in-memory states like `waiting_coding` onto history feeds).
pub fn query_live_active_threads_with_transport(
    transport: Option<&Transport>,
) -> Vec<ActiveThreadSummary> {
    let Some(transport) = transport else {
        return Vec::new();
    };
    let Ok(rt) = viewer_runtime() else {
        return Vec::new();
    };
    let t = transport.clone();
    let timeout_ms = if t.is_remote() { 1500 } else { 250 };
    rt.block_on(async move {
        let req_fut = t.request(&Request::Status);
        let Ok(Ok(Reply::Status(status))) =
            tokio::time::timeout(Duration::from_millis(timeout_ms), req_fut).await
        else {
            return Vec::new();
        };
        status.active_threads
    })
}

/// Send `Request::ScheduleRun` synchronously to the daemon.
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
    rt.block_on(async move { schedule_run_async(&t, target).await })
}

fn send_fire_and_forget_request_with_transport(transport: Option<&Transport>, request: Request) {
    let Some(transport) = transport else {
        return;
    };
    let Ok(rt) = viewer_runtime() else {
        return;
    };
    let t = transport.clone();
    let timeout_ms = if t.is_remote() { 1500 } else { 400 };
    rt.block_on(async move {
        let _ = tokio::time::timeout(Duration::from_millis(timeout_ms), t.request(&request)).await;
    });
}

/// Best-effort `Request::ScheduleReload` to wake the daemon scheduler after
/// pausing, resuming, or removing a schedule in `history.db`.
pub fn send_schedule_reload_best_effort(socket: Option<&Path>) {
    let t = socket.map(|p| Transport::LocalSocket(p.to_path_buf()));
    send_schedule_reload_best_effort_with_transport(t.as_ref());
}

pub fn send_schedule_reload_best_effort_with_transport(transport: Option<&Transport>) {
    send_fire_and_forget_request_with_transport(transport, Request::ScheduleReload);
}

/// Best-effort `Request::MemoryReload` to refresh `AGENTS.md` and clear any
/// active follow-up conversation after editing durable memory.
pub fn send_memory_reload_best_effort(socket: Option<&Path>) {
    let t = socket.map(|p| Transport::LocalSocket(p.to_path_buf()));
    send_memory_reload_best_effort_with_transport(t.as_ref());
}

pub fn send_memory_reload_best_effort_with_transport(transport: Option<&Transport>) {
    send_fire_and_forget_request_with_transport(transport, Request::MemoryReload);
}

/// Best-effort `Request::ProjectsReload` to rescan vault project hubs and
/// refresh the daemon's in-memory project index after edits.
pub fn send_projects_reload_best_effort(socket: Option<&Path>) {
    let t = socket.map(|p| Transport::LocalSocket(p.to_path_buf()));
    send_projects_reload_best_effort_with_transport(t.as_ref());
}

pub fn send_projects_reload_best_effort_with_transport(transport: Option<&Transport>) {
    send_fire_and_forget_request_with_transport(transport, Request::ProjectsReload);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn normalizes_ask_profile_strings() {
        assert_eq!(normalize_ask_profile(None), None);
        assert_eq!(normalize_ask_profile(Some("")), None);
        assert_eq!(normalize_ask_profile(Some("   ")), None);
        assert_eq!(normalize_ask_profile(Some("auto")), None);
        assert_eq!(normalize_ask_profile(Some("AUTO")), None);
        assert_eq!(normalize_ask_profile(Some(" deep ")), Some("deep".into()));
    }

    #[test]
    fn callback_helpers_surface_missing_transport_and_offline_socket_cleanly() {
        let (tx, rx) = mpsc::channel();
        send_schedule_run_with_callback(None, "morning".to_string(), move |res| {
            let _ = tx.send(res);
        });
        let err = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("callback invoked")
            .unwrap_err();
        assert!(err.to_string().contains("No daemon transport configured"));

        let missing_sock = std::env::temp_dir().join(format!(
            "hc-viewer-core-missing-{}.sock",
            std::process::id()
        ));
        let (ev_tx, ev_rx) = mpsc::channel();
        let _abort = spawn_attach_stream_with_sink(
            AttachStreamParams {
                socket: missing_sock,
                transport: None,
                state_dir: None,
                conversation_id: 99,
            },
            Arc::new(move |ev| {
                let _ = ev_tx.send(ev);
            }),
        );
        match ev_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("attach error delivered")
        {
            StreamUiEvent::AttachUnavailable {
                conversation_id, ..
            } => assert_eq!(conversation_id, 99),
            other => panic!("expected AttachUnavailable, got {other:?}"),
        }
    }

    fn press() -> CardPress {
        serde_json::from_value(serde_json::json!({
            "turnId": 7,
            "widgetId": "day_plan",
            "rev": "9f2c4e0a11d37b58",
            "control": "confirm",
            "values": { "task.0": true, "level": 40, "add": "Stamps" },
            "actionId": "6f1c0e1e7f0b",
        }))
        .expect("what the page sends")
    }

    /// Sends [`press`] to a daemon that answers with `replies`. Gives the
    /// request as it came, and the reply.
    fn answered(name: &str, replies: Vec<Reply>) -> (Request, CardActionReply) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let dir = std::env::temp_dir().join(format!("hc-card-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let _ = std::fs::remove_file(&socket);
        let rt = viewer_runtime().unwrap();
        let listener = {
            let _in_runtime = rt.enter();
            tokio::net::UnixListener::bind(&socket).unwrap()
        };
        let (asked, request) = mpsc::channel();
        rt.spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            asked.send(serde_json::from_str(&line).unwrap()).unwrap();
            for reply in replies {
                let line = serde_json::to_string(&reply).unwrap() + "\n";
                stream.write_all(line.as_bytes()).await.unwrap();
            }
        });
        let (tx, rx) = mpsc::channel();
        send_card_action_with_callback(Transport::LocalSocket(socket), press(), move |reply| {
            let _ = tx.send(reply);
        });
        let reply = rx.recv_timeout(Duration::from_secs(5)).expect("a reply");
        let request = request.recv_timeout(Duration::from_secs(5)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (request, reply)
    }

    /// Longer than the few seconds that other requests have.
    #[test]
    fn a_photo_may_take_its_time() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let dir = std::env::temp_dir().join(format!("hc-slow-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let _ = std::fs::remove_file(&socket);
        let picture = viewer_runtime().unwrap().block_on(async {
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                stream.read_line(&mut String::new()).await.unwrap();
                tokio::time::sleep(Duration::from_millis(5500)).await;
                let reply = r#"{"type":"widget_picture","outcome":"sent","etag":"e","mime":"image/png","data_base64":"AQID"}"#;
                stream.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
            });
            let wanted = CardPictureRequest {
                turn_id: 7,
                widget_id: "recipe".to_string(),
                rev: "9f2c".to_string(),
                etag: None,
            };
            let transport = Transport::NodeProxySocket(socket);
            // As the viewer does it.
            tokio::spawn(async move { CardPictures::default().get(&transport, wanted).await })
                .await
                .unwrap()
        });
        std::fs::remove_dir_all(&dir).unwrap();
        let (mime, bytes) = picture.unwrap();
        assert_eq!((mime.as_str(), &bytes[..]), ("image/png", &[1, 2, 3][..]));
    }

    #[test]
    fn a_photo_is_sent_again_only_when_it_has_changed() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let dir = std::env::temp_dir().join(format!("hc-same-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let _ = std::fs::remove_file(&socket);
        let sent = |etag: &str, data: &str| {
            format!(
                r#"{{"type":"widget_picture","outcome":"sent","etag":"{etag}","mime":"image/png","data_base64":"{data}"}}"#
            )
        };
        let outcome = |name: &str| format!(r#"{{"type":"widget_picture","outcome":"{name}"}}"#);
        let replies = [
            sent("a", "AQID"),
            outcome("unchanged"),
            sent("b", "BAUG"),
            outcome("missing"),
            outcome("unchanged"),
        ];
        let (asked, shown) = viewer_runtime().unwrap().block_on(async {
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let daemon = tokio::spawn(async move {
                let mut asked = Vec::new();
                for reply in replies {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut stream = BufReader::new(stream);
                    let mut line = String::new();
                    stream.read_line(&mut line).await.unwrap();
                    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                    asked.push(request["etag"].as_str().map(str::to_string));
                    stream
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .unwrap();
                }
                asked
            });
            let transport = Transport::NodeProxySocket(socket);
            let pictures = CardPictures::default();
            let mut shown = Vec::new();
            for _ in 0..5 {
                let wanted = CardPictureRequest {
                    turn_id: 7,
                    widget_id: "recipe".to_string(),
                    rev: "9f2c".to_string(),
                    etag: None,
                };
                let picture = pictures.get(&transport, wanted).await;
                shown.push(picture.ok().map(|(_, bytes)| bytes.to_vec()));
            }
            (daemon.await.unwrap(), shown)
        });
        std::fs::remove_dir_all(&dir).unwrap();
        let [a, b] = ["a", "b"].map(|etag| Some(etag.to_string()));
        assert_eq!(asked, [None, a.clone(), a, b.clone(), b]);
        let [first, second] = [Some(vec![1, 2, 3]), Some(vec![4, 5, 6])];
        assert_eq!(shown, [first.clone(), first, second.clone(), None, second]);
    }

    /// The same card can be there twice, in the conversation and in an answer.
    #[test]
    fn a_photo_that_is_on_its_way_is_not_sent_twice() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let dir = std::env::temp_dir().join(format!("hc-one-photo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("s");
        let _ = std::fs::remove_file(&socket);
        let (asked, shown) = viewer_runtime().unwrap().block_on(async {
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let daemon = tokio::spawn(async move {
                let mut asked = Vec::new();
                for reply in [
                    r#"{"type":"widget_picture","outcome":"sent","etag":"e","mime":"image/png","data_base64":"AQID"}"#,
                    r#"{"type":"widget_picture","outcome":"unchanged"}"#,
                ] {
                    let (stream, _) = listener.accept().await.unwrap();
                    let mut stream = BufReader::new(stream);
                    let mut line = String::new();
                    stream.read_line(&mut line).await.unwrap();
                    let request: serde_json::Value = serde_json::from_str(&line).unwrap();
                    asked.push(request["etag"].as_str().map(str::to_string));
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    let reply = format!("{reply}\n");
                    stream.write_all(reply.as_bytes()).await.unwrap();
                }
                asked
            });
            let transport = Transport::NodeProxySocket(socket);
            let pictures = CardPictures::default();
            let wanted = CardPictureRequest {
                turn_id: 7,
                widget_id: "recipe".to_string(),
                rev: "9f2c".to_string(),
                etag: None,
            };
            let shown = tokio::join!(
                pictures.get(&transport, wanted.clone()),
                pictures.get(&transport, wanted)
            );
            (daemon.await.unwrap(), shown)
        });
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(asked, [None, Some("e".to_string())]);
        assert_eq!(shown.0.unwrap(), shown.1.unwrap());
    }

    #[test]
    fn only_the_last_photos_are_kept() {
        let pictures = CardPictures::default();
        let slot = |turn_id| {
            pictures.slot(&CardPictureRequest {
                turn_id,
                widget_id: "recipe".to_string(),
                rev: "9f2c".to_string(),
                etag: None,
            })
        };
        let last = CardPictures::KEPT as u64;
        let first: Vec<_> = (0..last).map(slot).collect();
        // The first one is shown again, so the second is the oldest.
        slot(0);
        slot(last);
        assert!(Arc::ptr_eq(&slot(0), &first[0]));
        assert!(!Arc::ptr_eq(&slot(1), &first[1]));
    }

    fn done() -> Reply {
        serde_json::from_value(serde_json::json!({
            "type": "widget_action_result",
            "action_id": "6f1c0e1e7f0b",
            "outcome": "done",
            "widgets": [{ "turn_id": 7, "widget": {
                "id": "day_plan", "kind": "day_plan", "title": "Plan", "data": {},
            } }],
        }))
        .expect("a result")
    }

    #[test]
    fn a_card_action_without_a_turn_ends_with_its_result() {
        let (request, reply) = answered("result", vec![done()]);
        let Request::WidgetAction {
            turn_id,
            control,
            values,
            action_id,
            ..
        } = request
        else {
            panic!("{request:?}");
        };
        assert_eq!((turn_id, control.as_str()), (7, "confirm"));
        assert_eq!((values.len(), action_id.as_str()), (3, "6f1c0e1e7f0b"));
        let CardActionReply::Ended(result) = reply else {
            panic!("a turn");
        };
        // What the page reads.
        let event = serde_json::to_value(&result).unwrap();
        assert_eq!(event["actionId"], "6f1c0e1e7f0b");
        assert_eq!(event["outcome"], "done");
        assert_eq!(event["settled"], true);
        assert_eq!(event["widgets"][0]["turn_id"], 7);
        assert_eq!(event["widgets"][0]["widget"]["id"], "day_plan");
    }

    #[test]
    fn a_card_action_that_starts_a_turn_can_be_followed() {
        let answer: Reply = serde_json::from_value(serde_json::json!({
            "type": "answer", "id": 8, "text": "The plan is active.", "duration_ms": 1,
        }))
        .expect("an answer");
        let (_, reply) = answered("turn", vec![Reply::Accepted { id: 8 }, done(), answer]);
        let CardActionReply::Started(turn) = reply else {
            panic!("no turn");
        };
        assert_eq!(turn.id, 8);
        let (tx, rx) = mpsc::channel();
        turn.follow(
            None,
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
        );
        let next = || rx.recv_timeout(Duration::from_secs(5)).expect("an event");
        assert!(matches!(next(), StreamUiEvent::CardAction(result) if result.widgets.len() == 1));
        assert!(matches!(next(), StreamUiEvent::Done { id: 8, .. }));
    }

    #[test]
    fn an_action_that_is_still_under_way_is_not_settled() {
        // The same press keeps its id then, or the daemon would do it twice.
        for (reason, settled) in [("busy", false), ("changed", true)] {
            let refused: Reply = serde_json::from_value(serde_json::json!({
                "type": "widget_action_result",
                "action_id": "6f1c0e1e7f0b",
                "outcome": "refused",
                "reason": reason,
            }))
            .expect("a refusal");
            let (_, reply) = answered(reason, vec![refused]);
            assert!(
                matches!(reply, CardActionReply::Ended(result) if result.settled == settled),
                "{reason}"
            );
        }
    }

    #[test]
    fn a_card_action_always_gets_an_end() {
        // The page waits for it, and its buttons with it.
        let (_, reply) = answered("closed", Vec::new());
        assert!(matches!(
            reply,
            CardActionReply::Ended(CardActionResult { action_id, outcome: WidgetActionOutcome::Failed, settled: false, message, .. })
                if action_id == "6f1c0e1e7f0b" && !message.is_empty()
        ));
    }
}
