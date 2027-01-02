package io.github.m4r1vs.heycomputer.wire

import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.MapSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.descriptors.buildClassSerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.JsonDecoder
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonEncoder
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

@Serializable
enum class InputSource {
    @SerialName("cli")
    CLI,

    @SerialName("voice")
    VOICE,

    @SerialName("typed")
    TYPED,
}

@Serializable
enum class AttachmentKind {
    @SerialName("file")
    FILE,

    @SerialName("image")
    IMAGE,
}

@Serializable
enum class Lane {
    @SerialName("thread")
    THREAD,

    @SerialName("automated")
    AUTOMATED,

    @SerialName("caller")
    CALLER,

    @SerialName("restricted")
    RESTRICTED,
}

@Serializable
enum class TurnStatus {
    @SerialName("queued")
    QUEUED,

    @SerialName("running")
    RUNNING,

    @SerialName("needs_attention")
    NEEDS_ATTENTION,

    @SerialName("completed")
    COMPLETED,

    @SerialName("suppressed")
    SUPPRESSED,

    @SerialName("failed")
    FAILED,

    @SerialName("cancelled")
    CANCELLED,
}

@Serializable
enum class TurnOrigin {
    @SerialName("cli")
    CLI,

    @SerialName("voice")
    VOICE,

    @SerialName("typed")
    TYPED,

    @SerialName("schedule")
    SCHEDULE,

    @SerialName("schedule_script")
    SCHEDULE_SCRIPT,

    @SerialName("distill")
    DISTILL,
}

@Serializable
enum class ThreadRunState {
    @SerialName("needs_attention")
    NEEDS_ATTENTION,

    @SerialName("running")
    RUNNING,

    @SerialName("waiting_coding")
    WAITING_CODING,

    @SerialName("queued")
    QUEUED,
}

@Serializable
enum class StatusNoteKind {
    @SerialName("status")
    STATUS,

    @SerialName("narration")
    NARRATION,

    @SerialName("question")
    QUESTION,
}

@Serializable
enum class QuestionKind {
    @SerialName("yes_no")
    YES_NO,

    @SerialName("open")
    OPEN,
}

@Serializable
enum class FailReason {
    @SerialName("cancelled")
    CANCELLED,

    @SerialName("timeout")
    TIMEOUT,

    @SerialName("limit_reached")
    LIMIT_REACHED,

    @SerialName("agent_down")
    AGENT_DOWN,

    @SerialName("keyring_locked")
    KEYRING_LOCKED,

    @SerialName("agent_error")
    AGENT_ERROR,

    @SerialName("denied")
    DENIED,

    @SerialName("empty")
    EMPTY,

    @SerialName("network_error")
    NETWORK_ERROR,
}

@Serializable
enum class AgentState {
    @SerialName("down")
    DOWN,

    @SerialName("starting")
    STARTING,

    @SerialName("ready")
    READY,

    @SerialName("locked")
    LOCKED,
}

@Serializable
enum class McpOAuthWarningKind {
    @SerialName("missing_token")
    MISSING_TOKEN,

    @SerialName("token_expired")
    TOKEN_EXPIRED,

    @SerialName("missing_refresh_token")
    MISSING_REFRESH_TOKEN,

    @SerialName("refresh_failed")
    REFRESH_FAILED,

    @SerialName("unreadable_token_file")
    UNREADABLE_TOKEN_FILE,
}

@Serializable
data class Attachment(
    val kind: AttachmentKind,
    val path: String = "",
    val name: String? = null,
    @SerialName("data_base64")
    val dataBase64: String? = null,
    val text: String? = null,
)

@Serializable
data class OriginContext(
    @SerialName("device_id")
    val deviceId: String? = null,
    val host: String? = null,
    val platform: String? = null,
    val location: String? = null,
    @SerialName("ambient_context")
    val ambientContext: String? = null,
)

@Serializable
data class WidgetSpec(
    val id: String,
    /** The name in the answer's `::widget[...]` line, where it is not the [id]. */
    val slot: String? = null,
    val kind: String,
    val title: String,
    val data: JsonElement = JsonNull,
    /**
     * The card as a tree of elements (`Card` in `docs/openapi.json`), or null from an older daemon.
     * Raw, so that a tree this app cannot read costs one card and not the reply.
     */
    val view: JsonElement? = null,
    /** Which version of the card [view] shows. A [Request.WidgetAction] sends it back. */
    val rev: String? = null,
)

/** A card and the turn that shows it. */
@Serializable
data class TurnWidget(
    @SerialName("turn_id")
    val turnId: Long,
    val widget: WidgetSpec,
)

@Serializable
data class StatusNote(
    @SerialName("at_ms")
    val atMs: Long,
    val kind: StatusNoteKind,
    val text: String,
    val answer: String? = null,
)

@Serializable
data class PendingQuestion(
    val question: String,
    val kind: QuestionKind,
    @SerialName("asked_at_ms")
    val askedAtMs: Long,
)

@Serializable
data class InboxMessage(
    @SerialName("at_ms")
    val atMs: Long,
    val from: String,
    val text: String,
    /** The turn that the message gets when it is asked: cancel it to take the message back. */
    @SerialName("turn_id")
    val turnId: Long? = null,
)

@Serializable
data class AttachmentMeta(
    val kind: AttachmentKind,
    val name: String,
    @SerialName("mime_type")
    val mimeType: String,
    val bytes: Long,
)

@Serializable
data class McpOAuthWarning(
    val server: String,
    val kind: McpOAuthWarningKind,
    val detail: String,
)

@Serializable
data class ActiveThreadSummary(
    @SerialName("conversation_id")
    val conversationId: Long,
    @SerialName("turn_id")
    val turnId: Long,
    val status: ThreadRunState,
    val profile: String? = null,
    @SerialName("project_slug")
    val projectSlug: String? = null,
    val title: String,
    @SerialName("latest_status")
    val latestStatus: String? = null,
    @SerialName("pending_question")
    val pendingQuestion: PendingQuestion? = null,
    @SerialName("elapsed_secs")
    val elapsedSecs: Double,
    @SerialName("queued_followups")
    val queuedFollowups: Long = 0,
)

@Serializable
data class HistoryActiveThread(
    val id: Long,
    @SerialName("conversation_id")
    val conversationId: Long,
    val lane: Lane,
    val status: TurnStatus,
    val profile: String = "",
    @SerialName("project_slug")
    val projectSlug: String? = null,
    @SerialName("created_at_ms")
    val createdAtMs: Long,
    @SerialName("started_at_ms")
    val startedAtMs: Long? = null,
    @SerialName("elapsed_secs")
    val elapsedSecs: Long,
    val title: String,
    val request: String,
    val origin: TurnOrigin,
    @SerialName("root_origin")
    val rootOrigin: TurnOrigin? = null,
    @SerialName("schedule_id")
    val scheduleId: Long? = null,
    @SerialName("schedule_name")
    val scheduleName: String? = null,
    @SerialName("latest_status")
    val latestStatus: String? = null,
    @SerialName("pending_question")
    val pendingQuestion: PendingQuestion? = null,
)

@Serializable
data class HistoryItem(
    val id: Long,
    @SerialName("conversation_id")
    val conversationId: Long,
    @SerialName("turn_count")
    val turnCount: Long,
    val lane: Lane,
    val status: TurnStatus,
    val origin: TurnOrigin,
    @SerialName("root_origin")
    val rootOrigin: TurnOrigin? = null,
    val profile: String = "",
    @SerialName("schedule_id")
    val scheduleId: Long? = null,
    @SerialName("schedule_name")
    val scheduleName: String? = null,
    @SerialName("created_at_ms")
    val createdAtMs: Long,
    @SerialName("created_local")
    val createdLocal: String,
    @SerialName("created_date")
    val createdDate: String,
    @SerialName("relative_time")
    val relativeTime: String,
    val title: String,
    @SerialName("request_preview")
    val requestPreview: String,
    @SerialName("answer_preview")
    val answerPreview: String,
    @SerialName("widget_count")
    val widgetCount: Long,
    @SerialName("has_answer")
    val hasAnswer: Boolean,
    @SerialName("error_preview")
    val errorPreview: String? = null,
    @SerialName("project_slug")
    val projectSlug: String? = null,
    /** An answer that nobody has opened on any device. [Request.TurnSeen] takes the mark away. */
    val unseen: Boolean = false,
)

@Serializable
data class TurnRecord(
    val id: Long,
    val lane: Lane,
    val status: TurnStatus,
    val profile: String = "",
    @SerialName("session_id")
    val sessionId: String? = null,
    @SerialName("conversation_id")
    val conversationId: Long,
    @SerialName("created_at_ms")
    val createdAtMs: Long,
    @SerialName("started_at_ms")
    val startedAtMs: Long? = null,
    @SerialName("finished_at_ms")
    val finishedAtMs: Long? = null,
    val request: String,
    val answer: String,
    val denied: List<String> = emptyList(),
    val attachments: List<AttachmentMeta> = emptyList(),
    @SerialName("fail_reason")
    val failReason: String? = null,
    @SerialName("error_message")
    val errorMessage: String? = null,
    @SerialName("suppressed_token")
    val suppressedToken: String? = null,
    val widgets: List<WidgetSpec> = emptyList(),
    val origin: TurnOrigin = TurnOrigin.CLI,
    @SerialName("schedule_id")
    val scheduleId: Long? = null,
    val hidden: Boolean = false,
    val caller: String? = null,
    @SerialName("project_slug")
    val projectSlug: String? = null,
    @SerialName("status_notes")
    val statusNotes: List<StatusNote> = emptyList(),
    @SerialName("pending_question")
    val pendingQuestion: PendingQuestion? = null,
    @SerialName("tool_icons")
    val toolIcons: List<String> = emptyList(),
    @SerialName("thread_hop")
    val threadHop: Int = 0,
    @SerialName("origin_device_id")
    val originDeviceId: String? = null,
    @SerialName("origin_host")
    val originHost: String? = null,
    @SerialName("origin_platform")
    val originPlatform: String? = null,
    @SerialName("origin_location")
    val originLocation: String? = null,
    @SerialName("started_by_action")
    val startedByAction: String? = null,
)

/**
 * Outbound daemon requests used by the Android companion app.
 *
 * Uses a dedicated [RequestSerializer] that emits `"type"` explicitly so it
 * never collides with [WsClientFrame]'s `"op"` discriminator, and omits
 * defaulted `false`, empty, `InputSource.CLI`, and `null` fields to stay
 * compliant with Rust `#[serde(deny_unknown_fields)]`.
 */
@Serializable(with = RequestSerializer::class)
sealed interface Request {
    data class Ask(
        val text: String,
        val wait: Boolean = false,
        val new: Boolean = false,
        val profile: String? = null,
        val attachments: List<Attachment> = emptyList(),
        val source: InputSource = InputSource.CLI,
        val replyTo: Long? = null,
        val interrupt: Boolean = false,
        val stream: Boolean = false,
        val project: String? = null,
        val origin: OriginContext? = null,
    ) : Request

    data class Attach(
        val conversationId: Long,
    ) : Request

    data class AnswerQuestion(
        val conversationId: Long,
        val answer: String,
    ) : Request

    data class Cancel(
        val id: Long? = null,
        val keepCoding: Boolean = false,
    ) : Request

    data class HistoryFeed(
        val limit: Long? = null,
        val lane: Lane? = null,
        val noThreads: Boolean = false,
        val includeFailed: Boolean = false,
        val includeSuppressed: Boolean = false,
        val includeHidden: Boolean = false,
        val projectSlug: String? = null,
        val sinceMs: Long? = null,
        val query: String? = null,
    ) : Request

    data class ConversationGet(
        val id: Long,
        val includeLater: Boolean = true,
        val before: Long? = null,
        val limit: Long? = null,
    ) : Request

    data class TurnGet(
        val id: Long,
    ) : Request

    /** The reader has this turn on the screen, so its conversation is not [HistoryItem.unseen] on any device. */
    data class TurnSeen(
        val id: Long,
    ) : Request

    /**
     * The reader used the [control] of a card that the daemon acts on. The reply is one [Reply.WidgetActionResult]
     * or, if a turn starts with it, [Reply.Accepted] and the stream of that turn.
     */
    data class WidgetAction(
        val turnId: Long,
        val widgetId: String,
        val rev: String,
        val control: String,
        /** What all inputs of the card hold. */
        val values: Map<String, JsonPrimitive>,
        /** New for each press. The same one again only repeats a press whose answer was lost. */
        val actionId: String,
    ) : Request {
        // A field holds typed text, which must not get into a log.
        override fun toString() = "WidgetAction($turnId, $widgetId, $control, $actionId)"
    }

    /** The picture of a card that the owner has stored. The reply is one [Reply.WidgetPicture]. */
    data class WidgetPicture(
        val turnId: Long,
        val widgetId: String,
        val rev: String,
        /** Of the reply that brought the picture before, if it is still here. */
        val etag: String? = null,
    ) : Request

    data object Status : Request
}

object RequestSerializer : KSerializer<Request> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("Request")

    override fun serialize(encoder: Encoder, value: Request) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("RequestSerializer requires a JSON encoder")
        val obj = when (value) {
            is Request.Ask -> buildJsonObject {
                put("type", "ask")
                put("text", value.text)
                if (value.wait) put("wait", true)
                if (value.new) put("new", true)
                value.profile?.let { put("profile", it) }
                if (value.attachments.isNotEmpty()) {
                    put(
                        "attachments",
                        OutboundJson.encodeToJsonElement(
                            ListSerializer(Attachment.serializer()),
                            value.attachments,
                        ),
                    )
                }
                if (value.source != InputSource.CLI) {
                    put(
                        "source",
                        OutboundJson.encodeToJsonElement(InputSource.serializer(), value.source),
                    )
                }
                value.replyTo?.let { put("reply_to", it) }
                if (value.interrupt) put("interrupt", true)
                if (value.stream) put("stream", true)
                value.project?.let { put("project", it) }
                value.origin?.let {
                    put("origin", OutboundJson.encodeToJsonElement(OriginContext.serializer(), it))
                }
            }

            is Request.Attach -> buildJsonObject {
                put("type", "attach")
                put("conversation_id", value.conversationId)
            }

            is Request.AnswerQuestion -> buildJsonObject {
                put("type", "answer_question")
                put("conversation_id", value.conversationId)
                put("answer", value.answer)
            }

            is Request.WidgetAction -> buildJsonObject {
                put("type", "widget_action")
                put("turn_id", value.turnId)
                put("widget_id", value.widgetId)
                put("rev", value.rev)
                put("control", value.control)
                if (value.values.isNotEmpty()) put("values", JsonObject(value.values))
                put("action_id", value.actionId)
            }

            is Request.WidgetPicture -> buildJsonObject {
                put("type", "widget_picture")
                put("turn_id", value.turnId)
                put("widget_id", value.widgetId)
                put("rev", value.rev)
                value.etag?.let { put("etag", it) }
            }

            is Request.Cancel -> buildJsonObject {
                put("type", "cancel")
                value.id?.let { put("id", it) }
                if (value.keepCoding) put("keep_coding", true)
            }

            is Request.HistoryFeed -> buildJsonObject {
                put("type", "history_feed")
                value.limit?.let { put("limit", it) }
                value.lane?.let {
                    put("lane", OutboundJson.encodeToJsonElement(Lane.serializer(), it))
                }
                if (value.noThreads) put("no_threads", true)
                if (value.includeFailed) put("include_failed", true)
                if (value.includeSuppressed) put("include_suppressed", true)
                if (value.includeHidden) put("include_hidden", true)
                value.projectSlug?.let { put("project_slug", it) }
                value.sinceMs?.let { put("since_ms", it) }
                value.query?.let { put("query", it) }
            }

            is Request.ConversationGet -> buildJsonObject {
                put("type", "conversation_get")
                put("id", value.id)
                if (!value.includeLater) put("include_later", false)
                value.before?.let { put("before", it) }
                value.limit?.let { put("limit", it) }
            }

            is Request.TurnGet -> buildJsonObject {
                put("type", "turn_get")
                put("id", value.id)
            }

            is Request.TurnSeen -> buildJsonObject {
                put("type", "turn_seen")
                put("id", value.id)
            }

            Request.Status -> buildJsonObject {
                put("type", "status")
            }
        }
        jsonEncoder.encodeJsonElement(obj)
    }

    override fun deserialize(decoder: Decoder): Request {
        throw SerializationException("Request is outbound-only and does not support deserialization")
    }
}

/**
 * Inbound daemon replies. Unknown `"type"` tags decode to [Reply.Unknown] for
 * forward compatibility with newer server versions.
 */
@Serializable(with = ReplySerializer::class)
sealed interface Reply {
    @Serializable
    data class Accepted(val id: Long) : Reply

    @Serializable
    data class Progress(
        val id: Long,
        val status: String,
    ) : Reply

    @Serializable
    data class Chunk(
        val id: Long,
        val text: String,
    ) : Reply

    @Serializable
    data class Widget(
        val id: Long,
        val widget: WidgetSpec,
    ) : Reply

    @Serializable
    data class StatusNoteReply(
        val id: Long,
        val note: StatusNote,
    ) : Reply

    @Serializable
    data class Question(
        val id: Long,
        @SerialName("conversation_id")
        val conversationId: Long,
        val question: PendingQuestion,
    ) : Reply

    @Serializable
    data class QuestionCleared(
        val id: Long,
        @SerialName("conversation_id")
        val conversationId: Long,
        val answer: String,
    ) : Reply

    @Serializable
    data class InboxQueued(
        @SerialName("conversation_id")
        val conversationId: Long,
        val message: InboxMessage,
    ) : Reply

    /** The message with [turnId] does not wait any more: the running turn took it in, or somebody took it back. */
    @Serializable
    data class InboxRemoved(
        @SerialName("conversation_id")
        val conversationId: Long,
        @SerialName("turn_id")
        val turnId: Long,
        @SerialName("taken_in")
        val takenIn: Boolean = false,
    ) : Reply

    @Serializable
    data class Reset(val id: Long) : Reply

    @Serializable
    data class Answer(
        val id: Long,
        val text: String,
        val denied: List<String> = emptyList(),
        val suppressed: Boolean = false,
        val widgets: List<WidgetSpec> = emptyList(),
        @SerialName("conversation_id")
        val conversationId: Long? = null,
        val profile: String? = null,
        @SerialName("tool_icons")
        val toolIcons: List<String> = emptyList(),
        @SerialName("project_slug")
        val projectSlug: String? = null,
        @SerialName("status_notes")
        val statusNotes: List<StatusNote> = emptyList(),
    ) : Reply

    @Serializable
    data class Failed(
        val id: Long,
        val reason: FailReason,
        val message: String,
    ) : Reply

    @Serializable
    data class ThreadSnapshot(
        @SerialName("conversation_id")
        val conversationId: Long,
        @SerialName("turn_id")
        val turnId: Long,
        val status: ThreadRunState,
        val request: String,
        @SerialName("text_so_far")
        val textSoFar: String,
        val profile: String? = null,
        @SerialName("project_slug")
        val projectSlug: String? = null,
        val progress: String? = null,
        @SerialName("status_notes")
        val statusNotes: List<StatusNote> = emptyList(),
        val widgets: List<WidgetSpec> = emptyList(),
        @SerialName("pending_question")
        val pendingQuestion: PendingQuestion? = null,
        @SerialName("queued_messages")
        val queuedMessages: List<InboxMessage> = emptyList(),
    ) : Reply

    @Serializable
    data class HistoryFeed(
        @SerialName("now_ms")
        val nowMs: Long,
        val items: List<HistoryItem>,
        @SerialName("active_threads")
        val activeThreads: List<HistoryActiveThread>,
    ) : Reply

    @Serializable
    data class Conversation(
        val turns: List<TurnRecord>,
        @SerialName("has_more")
        val hasMore: Boolean = false,
    ) : Reply

    @Serializable
    data class Turn(
        val turn: TurnRecord? = null,
    ) : Reply

    @Serializable
    data class Status(
        val agent: AgentState,
        @SerialName("active_threads")
        val activeThreads: List<ActiveThreadSummary> = emptyList(),
        @SerialName("queued_threads")
        val queuedThreads: Long = 0,
        @SerialName("needs_attention_count")
        val needsAttentionCount: Long = 0,
        val handled: Long = 0,
        val speak: Boolean = false,
        val speaking: Boolean = false,
        @SerialName("speaking_turn_id")
        val speakingTurnId: Long? = null,
        @SerialName("running_schedules")
        val runningSchedules: List<Long> = emptyList(),
        @SerialName("mcp_oauth_warnings")
        val mcpOAuthWarnings: List<McpOAuthWarning> = emptyList(),
    ) : Reply

    /** What became of a [Request.WidgetAction]. */
    @Serializable
    data class WidgetActionResult(
        @SerialName("action_id")
        val actionId: String = "",
        /** `done`, `refused`, `unavailable` or `failed`. One this app does not know is a failure too. */
        val outcome: String = "",
        val reason: String? = null,
        /** For the reader. */
        val message: String = "",
        @SerialName("started_turn")
        val startedTurn: Long? = null,
        /** The daemon had this press before, and did nothing again. */
        val repeated: Boolean = false,
        /** Cards in the place of those with the same turn and id. */
        val widgets: List<TurnWidget> = emptyList(),
    ) : Reply {
        val isDone: Boolean get() = outcome == "done"
    }

    /** The answer to a [Request.WidgetPicture]. */
    @Serializable
    data class WidgetPicture(
        /** `sent`, `unchanged` or `missing`. One this app does not know is as good as `missing`. */
        val outcome: String = "",
        val etag: String? = null,
        val mime: String? = null,
        @SerialName("data_base64")
        val dataBase64: String? = null,
    ) : Reply {
        // The picture must not get into a log.
        override fun toString() = "WidgetPicture($outcome, $mime, ${dataBase64?.length ?: 0} characters)"
    }

    @Serializable
    data class Ok(val message: String) : Reply

    @Serializable
    data class Cancelled(val id: Long? = null) : Reply

    @Serializable
    data class Error(val message: String) : Reply

    data class Unknown(
        val type: String,
        val raw: JsonObject,
    ) : Reply
}

object ReplySerializer : KSerializer<Reply> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("Reply")

    override fun deserialize(decoder: Decoder): Reply {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("ReplySerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        val type = obj["type"]?.jsonPrimitive?.contentOrNull ?: ""
        return when (type) {
            "accepted" -> InboundJson.decodeFromJsonElement(Reply.Accepted.serializer(), obj)
            "progress" -> InboundJson.decodeFromJsonElement(Reply.Progress.serializer(), obj)
            "chunk" -> InboundJson.decodeFromJsonElement(Reply.Chunk.serializer(), obj)
            "widget" -> InboundJson.decodeFromJsonElement(Reply.Widget.serializer(), obj)
            "status_note" -> InboundJson.decodeFromJsonElement(Reply.StatusNoteReply.serializer(), obj)
            "question" -> InboundJson.decodeFromJsonElement(Reply.Question.serializer(), obj)
            "question_cleared" -> InboundJson.decodeFromJsonElement(Reply.QuestionCleared.serializer(), obj)
            "inbox_queued" -> InboundJson.decodeFromJsonElement(Reply.InboxQueued.serializer(), obj)
            "inbox_removed" -> InboundJson.decodeFromJsonElement(Reply.InboxRemoved.serializer(), obj)
            "reset" -> InboundJson.decodeFromJsonElement(Reply.Reset.serializer(), obj)
            "answer" -> InboundJson.decodeFromJsonElement(Reply.Answer.serializer(), obj)
            "failed" -> InboundJson.decodeFromJsonElement(Reply.Failed.serializer(), obj)
            "thread_snapshot" -> InboundJson.decodeFromJsonElement(Reply.ThreadSnapshot.serializer(), obj)
            "history_feed" -> InboundJson.decodeFromJsonElement(Reply.HistoryFeed.serializer(), obj)
            "conversation" -> InboundJson.decodeFromJsonElement(Reply.Conversation.serializer(), obj)
            "turn" -> InboundJson.decodeFromJsonElement(Reply.Turn.serializer(), obj)
            "status" -> InboundJson.decodeFromJsonElement(Reply.Status.serializer(), obj)
            "widget_action_result" -> InboundJson.decodeFromJsonElement(Reply.WidgetActionResult.serializer(), obj)
            "widget_picture" -> InboundJson.decodeFromJsonElement(Reply.WidgetPicture.serializer(), obj)
            "ok" -> InboundJson.decodeFromJsonElement(Reply.Ok.serializer(), obj)
            "cancelled" -> InboundJson.decodeFromJsonElement(Reply.Cancelled.serializer(), obj)
            "error" -> InboundJson.decodeFromJsonElement(Reply.Error.serializer(), obj)
            else -> Reply.Unknown(type = type, raw = obj)
        }
    }

    override fun serialize(encoder: Encoder, value: Reply) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("ReplySerializer requires a JSON encoder")
        val obj = when (value) {
            is Reply.Accepted -> withType("accepted", OutboundJson.encodeToJsonElement(Reply.Accepted.serializer(), value).jsonObject)
            is Reply.Progress -> withType("progress", OutboundJson.encodeToJsonElement(Reply.Progress.serializer(), value).jsonObject)
            is Reply.Chunk -> withType("chunk", OutboundJson.encodeToJsonElement(Reply.Chunk.serializer(), value).jsonObject)
            is Reply.Widget -> withType("widget", OutboundJson.encodeToJsonElement(Reply.Widget.serializer(), value).jsonObject)
            is Reply.StatusNoteReply -> withType("status_note", OutboundJson.encodeToJsonElement(Reply.StatusNoteReply.serializer(), value).jsonObject)
            is Reply.Question -> withType("question", OutboundJson.encodeToJsonElement(Reply.Question.serializer(), value).jsonObject)
            is Reply.QuestionCleared -> withType("question_cleared", OutboundJson.encodeToJsonElement(Reply.QuestionCleared.serializer(), value).jsonObject)
            is Reply.InboxQueued -> withType("inbox_queued", OutboundJson.encodeToJsonElement(Reply.InboxQueued.serializer(), value).jsonObject)
            is Reply.InboxRemoved -> withType("inbox_removed", OutboundJson.encodeToJsonElement(Reply.InboxRemoved.serializer(), value).jsonObject)
            is Reply.Reset -> withType("reset", OutboundJson.encodeToJsonElement(Reply.Reset.serializer(), value).jsonObject)
            is Reply.Answer -> withType("answer", OutboundJson.encodeToJsonElement(Reply.Answer.serializer(), value).jsonObject)
            is Reply.Failed -> withType("failed", OutboundJson.encodeToJsonElement(Reply.Failed.serializer(), value).jsonObject)
            is Reply.ThreadSnapshot -> withType("thread_snapshot", OutboundJson.encodeToJsonElement(Reply.ThreadSnapshot.serializer(), value).jsonObject)
            is Reply.HistoryFeed -> withType("history_feed", OutboundJson.encodeToJsonElement(Reply.HistoryFeed.serializer(), value).jsonObject)
            is Reply.Conversation -> withType("conversation", OutboundJson.encodeToJsonElement(Reply.Conversation.serializer(), value).jsonObject)
            is Reply.Turn -> withType("turn", OutboundJson.encodeToJsonElement(Reply.Turn.serializer(), value).jsonObject)
            is Reply.Status -> withType("status", OutboundJson.encodeToJsonElement(Reply.Status.serializer(), value).jsonObject)
            is Reply.WidgetActionResult ->
                withType(
                    "widget_action_result",
                    OutboundJson.encodeToJsonElement(Reply.WidgetActionResult.serializer(), value).jsonObject,
                )
            is Reply.WidgetPicture ->
                withType("widget_picture", OutboundJson.encodeToJsonElement(Reply.WidgetPicture.serializer(), value).jsonObject)
            is Reply.Ok -> withType("ok", OutboundJson.encodeToJsonElement(Reply.Ok.serializer(), value).jsonObject)
            is Reply.Cancelled -> withType("cancelled", OutboundJson.encodeToJsonElement(Reply.Cancelled.serializer(), value).jsonObject)
            is Reply.Error -> withType("error", OutboundJson.encodeToJsonElement(Reply.Error.serializer(), value).jsonObject)
            is Reply.Unknown -> value.raw
        }
        jsonEncoder.encodeJsonElement(obj)
    }

    private fun withType(type: String, fields: JsonObject): JsonObject = buildJsonObject {
        put("type", type)
        for ((k, v) in fields) {
            if (k != "type") put(k, v)
        }
    }
}

/**
 * Client-to-server multiplexed WebSocket JSON frame (`/v1/ws`).
 */
@Serializable(with = WsClientFrameSerializer::class)
sealed interface WsClientFrame {
    data class RequestFrame(
        val reqId: String,
        val request: Request,
    ) : WsClientFrame

    data class CancelRequest(
        val reqId: String,
    ) : WsClientFrame

    data class Ping(
        val tsMs: Long? = null,
    ) : WsClientFrame

    data class NodePresenceFrame(
        val presence: NodePresence,
    ) : WsClientFrame

    data class NodeRpcResponseFrame(
        val rpcId: String,
        val result: NodeRpcResult,
    ) : WsClientFrame
}

object WsClientFrameSerializer : KSerializer<WsClientFrame> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("WsClientFrame")

    override fun serialize(encoder: Encoder, value: WsClientFrame) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("WsClientFrameSerializer requires a JSON encoder")
        val obj = when (value) {
            is WsClientFrame.RequestFrame -> buildJsonObject {
                put("op", "request")
                put("req_id", value.reqId)
                put("request", OutboundJson.encodeToJsonElement(Request.serializer(), value.request))
            }

            is WsClientFrame.CancelRequest -> buildJsonObject {
                put("op", "cancel_request")
                put("req_id", value.reqId)
            }

            is WsClientFrame.Ping -> buildJsonObject {
                put("op", "ping")
                value.tsMs?.let { put("ts_ms", it) }
            }

            is WsClientFrame.NodePresenceFrame -> buildJsonObject {
                put("op", "node_presence")
                put(
                    "presence",
                    OutboundJson.encodeToJsonElement(NodePresence.serializer(), value.presence),
                )
            }

            is WsClientFrame.NodeRpcResponseFrame -> buildJsonObject {
                put("op", "node_rpc_response")
                put("rpc_id", value.rpcId)
                put(
                    "result",
                    OutboundJson.encodeToJsonElement(NodeRpcResult.serializer(), value.result),
                )
            }
        }
        jsonEncoder.encodeJsonElement(obj)
    }

    override fun deserialize(decoder: Decoder): WsClientFrame {
        throw SerializationException("WsClientFrame is outbound-only and does not support deserialization")
    }
}

/**
 * Server-to-client multiplexed WebSocket JSON frame (`/v1/ws`).
 * Unknown `"op"` tags decode to [WsServerFrame.Unknown] for forward compatibility.
 */
@Serializable(with = WsServerFrameSerializer::class)
sealed interface WsServerFrame {
    @Serializable
    data class Hello(
        @SerialName("protocol_version")
        val protocolVersion: Long,
        @SerialName("device_id")
        val deviceId: String? = null,
        val role: DeviceRole? = null,
    ) : WsServerFrame

    @Serializable
    data class ReplyFrame(
        @SerialName("req_id")
        val reqId: String,
        val reply: Reply,
    ) : WsServerFrame

    @Serializable
    data class Done(
        @SerialName("req_id")
        val reqId: String,
    ) : WsServerFrame

    @Serializable
    data class Pong(
        @SerialName("ts_ms")
        val tsMs: Long? = null,
    ) : WsServerFrame

    @Serializable
    data class Error(
        @SerialName("req_id")
        val reqId: String? = null,
        val message: String,
    ) : WsServerFrame

    @Serializable
    data class NodeRpcRequestFrame(
        @SerialName("rpc_id")
        val rpcId: String,
        val rpc: NodeRpc,
    ) : WsServerFrame

    @Serializable
    data class PushEventFrame(
        val event: PushEvent,
    ) : WsServerFrame

    data class Unknown(
        val op: String,
        val raw: JsonObject,
    ) : WsServerFrame
}

object WsServerFrameSerializer : KSerializer<WsServerFrame> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("WsServerFrame")

    override fun deserialize(decoder: Decoder): WsServerFrame {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("WsServerFrameSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        val op = obj["op"]?.jsonPrimitive?.contentOrNull ?: ""
        return when (op) {
            "hello" -> InboundJson.decodeFromJsonElement(WsServerFrame.Hello.serializer(), obj)
            "reply" -> InboundJson.decodeFromJsonElement(WsServerFrame.ReplyFrame.serializer(), obj)
            "done" -> InboundJson.decodeFromJsonElement(WsServerFrame.Done.serializer(), obj)
            "pong" -> InboundJson.decodeFromJsonElement(WsServerFrame.Pong.serializer(), obj)
            "error" -> InboundJson.decodeFromJsonElement(WsServerFrame.Error.serializer(), obj)
            "node_rpc_request" -> InboundJson.decodeFromJsonElement(
                WsServerFrame.NodeRpcRequestFrame.serializer(),
                obj,
            )
            "push_event" -> InboundJson.decodeFromJsonElement(
                WsServerFrame.PushEventFrame.serializer(),
                obj,
            )
            else -> WsServerFrame.Unknown(op = op, raw = obj)
        }
    }

    override fun serialize(encoder: Encoder, value: WsServerFrame) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("WsServerFrameSerializer requires a JSON encoder")
        val obj = when (value) {
            is WsServerFrame.Hello -> withOp("hello", OutboundJson.encodeToJsonElement(WsServerFrame.Hello.serializer(), value).jsonObject)
            is WsServerFrame.ReplyFrame -> withOp("reply", OutboundJson.encodeToJsonElement(WsServerFrame.ReplyFrame.serializer(), value).jsonObject)
            is WsServerFrame.Done -> withOp("done", OutboundJson.encodeToJsonElement(WsServerFrame.Done.serializer(), value).jsonObject)
            is WsServerFrame.Pong -> withOp("pong", OutboundJson.encodeToJsonElement(WsServerFrame.Pong.serializer(), value).jsonObject)
            is WsServerFrame.Error -> withOp("error", OutboundJson.encodeToJsonElement(WsServerFrame.Error.serializer(), value).jsonObject)
            is WsServerFrame.NodeRpcRequestFrame -> withOp(
                "node_rpc_request",
                OutboundJson.encodeToJsonElement(WsServerFrame.NodeRpcRequestFrame.serializer(), value).jsonObject,
            )
            is WsServerFrame.PushEventFrame -> withOp(
                "push_event",
                OutboundJson.encodeToJsonElement(WsServerFrame.PushEventFrame.serializer(), value).jsonObject,
            )
            is WsServerFrame.Unknown -> value.raw
        }
        jsonEncoder.encodeJsonElement(obj)
    }

    private fun withOp(op: String, fields: JsonObject): JsonObject = buildJsonObject {
        put("op", op)
        for ((k, v) in fields) {
            if (k != "op") put(k, v)
        }
    }
}

@Serializable
enum class Actor {
    @SerialName("human")
    HUMAN,

    @SerialName("automated")
    AUTOMATED,
}

@Serializable
enum class NodeErrorCode {
    @SerialName("unauthorized_lane")
    UNAUTHORIZED_LANE,

    @SerialName("denied_command")
    DENIED_COMMAND,

    @SerialName("offline")
    OFFLINE,

    @SerialName("timeout")
    TIMEOUT,

    @SerialName("unsupported_capability")
    UNSUPPORTED_CAPABILITY,

    @SerialName("invalid_argument")
    INVALID_ARGUMENT,

    @SerialName("failed")
    FAILED,
}

@Serializable
data class NodeCapabilities(
    @SerialName("gather_context")
    val gatherContext: Boolean = false,
    val present: Boolean = false,
    val dismiss: Boolean = false,
    @SerialName("clipboard_copy")
    val clipboardCopy: Boolean = false,
    @SerialName("open_url")
    val openUrl: Boolean = false,
    @SerialName("open_viewer")
    val openViewer: Boolean = false,
    val exec: Boolean = false,
    val tts: Boolean = false,
    val coding: Boolean = false,
    @SerialName("phone_clock")
    val phoneClock: Boolean = false,
    @SerialName("phone_device")
    val phoneDevice: Boolean = false,
    @SerialName("phone_notifications")
    val phoneNotifications: Boolean = false,
    @SerialName("phone_ui")
    val phoneUi: Boolean = false,
    @SerialName("phone_notify")
    val phoneNotify: Boolean = false,
)

@Serializable
enum class NodeUrgency {
    @SerialName("low")
    LOW,

    @SerialName("normal")
    NORMAL,
}

@Serializable
enum class NodePresentationKind {
    @SerialName("notification")
    NOTIFICATION,

    @SerialName("question")
    QUESTION,

    @SerialName("completion")
    COMPLETION,

    @SerialName("draft")
    DRAFT,
}

/**
 * A button of a notification. The server decides which there are and what they say. [id] is a
 * string, so that one this app does not know is left out and the notification still shows.
 */
@Serializable
data class NotificationAction(
    val id: String,
    val label: String,
)

@Serializable
data class NodePresentation(
    val title: String = "",
    val body: String = "",
    /** What to copy, if that is not the body. */
    val text: String = "",
    val actions: List<NotificationAction> = emptyList(),
    val urgency: NodeUrgency = NodeUrgency.NORMAL,
    @SerialName("conversation_id")
    val conversationId: Long? = null,
    @SerialName("turn_id")
    val turnId: Long? = null,
    val kind: NodePresentationKind = NodePresentationKind.NOTIFICATION,
    val speak: Boolean = false,
)

@Serializable(with = PushEventSerializer::class)
sealed interface PushEvent {
    @Serializable
    data class Present(
        @SerialName("event_id")
        val eventId: String,
        @SerialName("conversation_id")
        val conversationId: Long? = null,
        @SerialName("turn_id")
        val turnId: Long? = null,
        val item: NodePresentation,
    ) : PushEvent

    @Serializable
    data class Dismiss(
        @SerialName("conversation_id")
        val conversationId: Long,
        @SerialName("turn_id")
        val turnId: Long? = null,
        val reason: String = "",
    ) : PushEvent

    data class Unknown(
        val kind: String,
        val raw: JsonObject,
    ) : PushEvent
}

object PushEventSerializer : KSerializer<PushEvent> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("PushEvent")

    override fun deserialize(decoder: Decoder): PushEvent {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("PushEventSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        val kind = obj["kind"]?.jsonPrimitive?.contentOrNull.orEmpty()
        return when (kind) {
            "present" -> InboundJson.decodeFromJsonElement(PushEvent.Present.serializer(), obj)
            "dismiss" -> InboundJson.decodeFromJsonElement(PushEvent.Dismiss.serializer(), obj)
            else -> PushEvent.Unknown(kind = kind, raw = obj)
        }
    }

    override fun serialize(encoder: Encoder, value: PushEvent) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("PushEventSerializer requires a JSON encoder")
        val obj = when (value) {
            is PushEvent.Present -> withTag(
                "kind",
                "present",
                OutboundJson.encodeToJsonElement(PushEvent.Present.serializer(), value).jsonObject,
            )
            is PushEvent.Dismiss -> withTag(
                "kind",
                "dismiss",
                OutboundJson.encodeToJsonElement(PushEvent.Dismiss.serializer(), value).jsonObject,
            )
            is PushEvent.Unknown -> value.raw
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable
data class NodePresence(
    val locked: Boolean = false,
    @SerialName("location_tag")
    val locationTag: String = "",
    @SerialName("idle_secs")
    val idleSecs: Long = 0L,
    @SerialName("active_window_hint")
    val activeWindowHint: String? = null,
    val capabilities: NodeCapabilities = NodeCapabilities(),
)

@Serializable
data class NodeExecAuth(
    @SerialName("turn_id")
    val turnId: Long,
    @SerialName("conversation_id")
    val conversationId: Long,
    val actor: Actor,
    val lane: Lane,
)

@Serializable
enum class Weekday {
    @SerialName("sun")
    SUN,

    @SerialName("mon")
    MON,

    @SerialName("tue")
    TUE,

    @SerialName("wed")
    WED,

    @SerialName("thu")
    THU,

    @SerialName("fri")
    FRI,

    @SerialName("sat")
    SAT,
    ;

    fun toCalendarDay(): Int = when (this) {
        SUN -> java.util.Calendar.SUNDAY
        MON -> java.util.Calendar.MONDAY
        TUE -> java.util.Calendar.TUESDAY
        WED -> java.util.Calendar.WEDNESDAY
        THU -> java.util.Calendar.THURSDAY
        FRI -> java.util.Calendar.FRIDAY
        SAT -> java.util.Calendar.SATURDAY
    }
}

@Serializable
enum class StopwatchCommand {
    @SerialName("start")
    START,

    @SerialName("pause")
    PAUSE,

    @SerialName("resume")
    RESUME,

    @SerialName("lap")
    LAP,

    @SerialName("reset")
    RESET,

    @SerialName("status")
    STATUS,
}

@Serializable(with = PhoneClockActionSerializer::class)
sealed interface PhoneClockAction {
    @Serializable
    data class SetAlarm(
        val hour: Int,
        val minute: Int,
        val message: String? = null,
        val days: List<Weekday>? = null,
        val vibrate: Boolean? = null,
        @SerialName("skip_ui")
        val skipUi: Boolean? = null,
    ) : PhoneClockAction

    @Serializable
    data class DismissAlarm(
        @SerialName("search_mode")
        val searchMode: String? = null,
        val message: String? = null,
        val hour: Int? = null,
        val minute: Int? = null,
    ) : PhoneClockAction

    data object SnoozeAlarm : PhoneClockAction

    data object ShowAlarms : PhoneClockAction

    @Serializable
    data class SetTimer(
        @SerialName("length_seconds")
        val lengthSeconds: Int,
        val message: String? = null,
        @SerialName("skip_ui")
        val skipUi: Boolean? = null,
    ) : PhoneClockAction

    data object DismissTimer : PhoneClockAction

    data object ShowTimers : PhoneClockAction

    @Serializable
    data class Stopwatch(
        val command: StopwatchCommand,
    ) : PhoneClockAction
}

object PhoneClockActionSerializer : KSerializer<PhoneClockAction> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("PhoneClockAction")

    override fun deserialize(decoder: Decoder): PhoneClockAction {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("PhoneClockActionSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        return when (val op = obj["op"]?.jsonPrimitive?.contentOrNull.orEmpty()) {
            "set_alarm" -> InboundJson.decodeFromJsonElement(PhoneClockAction.SetAlarm.serializer(), obj)
            "dismiss_alarm" -> InboundJson.decodeFromJsonElement(PhoneClockAction.DismissAlarm.serializer(), obj)
            "snooze_alarm" -> PhoneClockAction.SnoozeAlarm
            "show_alarms" -> PhoneClockAction.ShowAlarms
            "set_timer" -> InboundJson.decodeFromJsonElement(PhoneClockAction.SetTimer.serializer(), obj)
            "dismiss_timer" -> PhoneClockAction.DismissTimer
            "show_timers" -> PhoneClockAction.ShowTimers
            "stopwatch" -> InboundJson.decodeFromJsonElement(PhoneClockAction.Stopwatch.serializer(), obj)
            else -> throw SerializationException("Unknown PhoneClockAction op: '$op'")
        }
    }

    override fun serialize(encoder: Encoder, value: PhoneClockAction) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("PhoneClockActionSerializer requires a JSON encoder")
        val obj = when (value) {
            is PhoneClockAction.SetAlarm -> withTag("op", "set_alarm", buildJsonObject {
                put("hour", value.hour)
                put("minute", value.minute)
                value.message?.let { put("message", it) }
                value.days?.let {
                    put("days", OutboundJson.encodeToJsonElement(ListSerializer(Weekday.serializer()), it))
                }
                value.vibrate?.let { put("vibrate", it) }
                value.skipUi?.let { put("skip_ui", it) }
            })
            is PhoneClockAction.DismissAlarm -> withTag("op", "dismiss_alarm", buildJsonObject {
                value.searchMode?.let { put("search_mode", it) }
                value.message?.let { put("message", it) }
                value.hour?.let { put("hour", it) }
                value.minute?.let { put("minute", it) }
            })
            PhoneClockAction.SnoozeAlarm -> buildJsonObject { put("op", "snooze_alarm") }
            PhoneClockAction.ShowAlarms -> buildJsonObject { put("op", "show_alarms") }
            is PhoneClockAction.SetTimer -> withTag("op", "set_timer", buildJsonObject {
                put("length_seconds", value.lengthSeconds)
                value.message?.let { put("message", it) }
                value.skipUi?.let { put("skip_ui", it) }
            })
            PhoneClockAction.DismissTimer -> buildJsonObject { put("op", "dismiss_timer") }
            PhoneClockAction.ShowTimers -> buildJsonObject { put("op", "show_timers") }
            is PhoneClockAction.Stopwatch -> withTag("op", "stopwatch", buildJsonObject {
                put("command", OutboundJson.encodeToJsonElement(StopwatchCommand.serializer(), value.command))
            })
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable
enum class AudioStream {
    @SerialName("media")
    MEDIA,

    @SerialName("ring")
    RING,

    @SerialName("alarm")
    ALARM,

    @SerialName("notification")
    NOTIFICATION,

    @SerialName("call")
    CALL,
}

@Serializable
enum class RingerMode {
    @SerialName("normal")
    NORMAL,

    @SerialName("vibrate")
    VIBRATE,

    @SerialName("silent")
    SILENT,
}

@Serializable
enum class MediaCommand {
    @SerialName("play")
    PLAY,

    @SerialName("pause")
    PAUSE,

    @SerialName("toggle")
    TOGGLE,

    @SerialName("next")
    NEXT,

    @SerialName("previous")
    PREVIOUS,

    @SerialName("stop")
    STOP,
}

@Serializable
enum class DndMode {
    @SerialName("off")
    OFF,

    @SerialName("priority")
    PRIORITY,

    @SerialName("alarms_only")
    ALARMS_ONLY,

    @SerialName("total_silence")
    TOTAL_SILENCE,
}

@Serializable(with = PhoneDeviceActionSerializer::class)
sealed interface PhoneDeviceAction {
    data object GetState : PhoneDeviceAction

    @Serializable
    data class SetVolume(
        val stream: AudioStream,
        @SerialName("level_percent")
        val levelPercent: Int? = null,
        @SerialName("delta_steps")
        val deltaSteps: Int? = null,
        val mute: Boolean? = null,
    ) : PhoneDeviceAction

    @Serializable
    data class SetRingerMode(
        val mode: RingerMode,
    ) : PhoneDeviceAction

    @Serializable
    data class MediaControl(
        val command: MediaCommand,
    ) : PhoneDeviceAction

    @Serializable
    data class SetDnd(
        val mode: DndMode,
    ) : PhoneDeviceAction

    @Serializable
    data class SetFlashlight(
        val enabled: Boolean,
    ) : PhoneDeviceAction

    @Serializable
    data class SetBrightness(
        @SerialName("level_percent")
        val levelPercent: Int? = null,
        val auto: Boolean? = null,
    ) : PhoneDeviceAction

    @Serializable
    data class SetScreenTimeout(
        val seconds: Int,
    ) : PhoneDeviceAction

    @Serializable
    data class ListApps(
        val query: String? = null,
        val limit: Int? = null,
    ) : PhoneDeviceAction

    @Serializable
    data class LaunchApp(
        @SerialName("package_name")
        val packageName: String? = null,
        @SerialName("app_name")
        val appName: String? = null,
    ) : PhoneDeviceAction

    @Serializable
    data class OpenIntent(
        val action: String,
        val uri: String? = null,
        @SerialName("package_name")
        val packageName: String? = null,
        @SerialName("mime_type")
        val mimeType: String? = null,
        val extras: Map<String, String>? = null,
    ) : PhoneDeviceAction
}

object PhoneDeviceActionSerializer : KSerializer<PhoneDeviceAction> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("PhoneDeviceAction")

    override fun deserialize(decoder: Decoder): PhoneDeviceAction {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("PhoneDeviceActionSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        return when (val op = obj["op"]?.jsonPrimitive?.contentOrNull.orEmpty()) {
            "get_state" -> PhoneDeviceAction.GetState
            "set_volume" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.SetVolume.serializer(), obj)
            "set_ringer_mode" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.SetRingerMode.serializer(), obj)
            "media_control" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.MediaControl.serializer(), obj)
            "set_dnd" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.SetDnd.serializer(), obj)
            "set_flashlight" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.SetFlashlight.serializer(), obj)
            "set_brightness" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.SetBrightness.serializer(), obj)
            "set_screen_timeout" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.SetScreenTimeout.serializer(), obj)
            "list_apps" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.ListApps.serializer(), obj)
            "launch_app" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.LaunchApp.serializer(), obj)
            "open_intent" -> InboundJson.decodeFromJsonElement(PhoneDeviceAction.OpenIntent.serializer(), obj)
            else -> throw SerializationException("Unknown PhoneDeviceAction op: '$op'")
        }
    }

    override fun serialize(encoder: Encoder, value: PhoneDeviceAction) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("PhoneDeviceActionSerializer requires a JSON encoder")
        val obj = when (value) {
            PhoneDeviceAction.GetState -> buildJsonObject { put("op", "get_state") }
            is PhoneDeviceAction.SetVolume -> withTag("op", "set_volume", buildJsonObject {
                put("stream", OutboundJson.encodeToJsonElement(AudioStream.serializer(), value.stream))
                value.levelPercent?.let { put("level_percent", it) }
                value.deltaSteps?.let { put("delta_steps", it) }
                value.mute?.let { put("mute", it) }
            })
            is PhoneDeviceAction.SetRingerMode -> withTag("op", "set_ringer_mode", buildJsonObject {
                put("mode", OutboundJson.encodeToJsonElement(RingerMode.serializer(), value.mode))
            })
            is PhoneDeviceAction.MediaControl -> withTag("op", "media_control", buildJsonObject {
                put("command", OutboundJson.encodeToJsonElement(MediaCommand.serializer(), value.command))
            })
            is PhoneDeviceAction.SetDnd -> withTag("op", "set_dnd", buildJsonObject {
                put("mode", OutboundJson.encodeToJsonElement(DndMode.serializer(), value.mode))
            })
            is PhoneDeviceAction.SetFlashlight -> withTag("op", "set_flashlight", buildJsonObject {
                put("enabled", value.enabled)
            })
            is PhoneDeviceAction.SetBrightness -> withTag("op", "set_brightness", buildJsonObject {
                value.levelPercent?.let { put("level_percent", it) }
                value.auto?.let { put("auto", it) }
            })
            is PhoneDeviceAction.SetScreenTimeout -> withTag("op", "set_screen_timeout", buildJsonObject {
                put("seconds", value.seconds)
            })
            is PhoneDeviceAction.ListApps -> withTag("op", "list_apps", buildJsonObject {
                value.query?.let { put("query", it) }
                value.limit?.let { put("limit", it) }
            })
            is PhoneDeviceAction.LaunchApp -> withTag("op", "launch_app", buildJsonObject {
                value.packageName?.let { put("package_name", it) }
                value.appName?.let { put("app_name", it) }
            })
            is PhoneDeviceAction.OpenIntent -> withTag("op", "open_intent", buildJsonObject {
                put("action", value.action)
                value.uri?.let { put("uri", it) }
                value.packageName?.let { put("package_name", it) }
                value.mimeType?.let { put("mime_type", it) }
                value.extras?.let {
                    put(
                        "extras",
                        OutboundJson.encodeToJsonElement(
                            MapSerializer(String.serializer(), String.serializer()),
                            it,
                        ),
                    )
                }
            })
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable(with = PhoneNotificationActionSerializer::class)
sealed interface PhoneNotificationAction {
    @Serializable
    data class ListNotifications(
        @SerialName("package_name")
        val packageName: String? = null,
        val limit: Int? = null,
    ) : PhoneNotificationAction

    @Serializable
    data class Dismiss(
        val key: String,
    ) : PhoneNotificationAction

    data object DismissAll : PhoneNotificationAction

    @Serializable
    data class Reply(
        val key: String,
        val text: String,
    ) : PhoneNotificationAction

    @Serializable
    data class InvokeAction(
        val key: String,
        @SerialName("action_index")
        val actionIndex: Int,
    ) : PhoneNotificationAction
}

object PhoneNotificationActionSerializer : KSerializer<PhoneNotificationAction> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("PhoneNotificationAction")

    override fun deserialize(decoder: Decoder): PhoneNotificationAction {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("PhoneNotificationActionSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        return when (val op = obj["op"]?.jsonPrimitive?.contentOrNull.orEmpty()) {
            "list" -> InboundJson.decodeFromJsonElement(PhoneNotificationAction.ListNotifications.serializer(), obj)
            "dismiss" -> InboundJson.decodeFromJsonElement(PhoneNotificationAction.Dismiss.serializer(), obj)
            "dismiss_all" -> PhoneNotificationAction.DismissAll
            "reply" -> InboundJson.decodeFromJsonElement(PhoneNotificationAction.Reply.serializer(), obj)
            "invoke_action" -> InboundJson.decodeFromJsonElement(PhoneNotificationAction.InvokeAction.serializer(), obj)
            else -> throw SerializationException("Unknown PhoneNotificationAction op: '$op'")
        }
    }

    override fun serialize(encoder: Encoder, value: PhoneNotificationAction) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("PhoneNotificationActionSerializer requires a JSON encoder")
        val obj = when (value) {
            is PhoneNotificationAction.ListNotifications -> withTag("op", "list", buildJsonObject {
                value.packageName?.let { put("package_name", it) }
                value.limit?.let { put("limit", it) }
            })
            is PhoneNotificationAction.Dismiss -> withTag("op", "dismiss", buildJsonObject {
                put("key", value.key)
            })
            PhoneNotificationAction.DismissAll -> buildJsonObject { put("op", "dismiss_all") }
            is PhoneNotificationAction.Reply -> withTag("op", "reply", buildJsonObject {
                put("key", value.key)
                put("text", value.text)
            })
            is PhoneNotificationAction.InvokeAction -> withTag("op", "invoke_action", buildJsonObject {
                put("key", value.key)
                put("action_index", value.actionIndex)
            })
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable
enum class ScrollDirection {
    @SerialName("up")
    UP,

    @SerialName("down")
    DOWN,

    @SerialName("left")
    LEFT,

    @SerialName("right")
    RIGHT,
}

@Serializable
enum class PhoneGlobalAction {
    @SerialName("back")
    BACK,

    @SerialName("home")
    HOME,

    @SerialName("recents")
    RECENTS,

    @SerialName("notifications")
    NOTIFICATIONS,

    @SerialName("quick_settings")
    QUICK_SETTINGS,

    @SerialName("lock_screen")
    LOCK_SCREEN,

    @SerialName("dismiss_notification_shade")
    DISMISS_NOTIFICATION_SHADE,

    @SerialName("media_play_pause")
    MEDIA_PLAY_PAUSE,
}

@Serializable(with = GesturePointSerializer::class)
data class GesturePoint(
    val x: Int,
    val y: Int,
)

object GesturePointSerializer : KSerializer<GesturePoint> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("GesturePoint")

    override fun deserialize(decoder: Decoder): GesturePoint {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("GesturePointSerializer requires a JSON decoder")
        val arr = jsonDecoder.decodeJsonElement().jsonArray
        if (arr.size != 2) {
            throw SerializationException("GesturePoint requires [x, y] with 2 elements, got ${arr.size}")
        }
        val x = arr[0].jsonPrimitive.content.toIntOrNull()
            ?: throw SerializationException("GesturePoint x must be an integer")
        val y = arr[1].jsonPrimitive.content.toIntOrNull()
            ?: throw SerializationException("GesturePoint y must be an integer")
        return GesturePoint(x = x, y = y)
    }

    override fun serialize(encoder: Encoder, value: GesturePoint) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("GesturePointSerializer requires a JSON encoder")
        jsonEncoder.encodeJsonElement(
            buildJsonArray {
                add(JsonPrimitive(value.x))
                add(JsonPrimitive(value.y))
            },
        )
    }
}

@Serializable
data class GestureStroke(
    val points: List<GesturePoint>,
    @SerialName("duration_ms")
    val durationMs: Int? = null,
    @SerialName("hold_start_ms")
    val holdStartMs: Int? = null,
    @SerialName("hold_end_ms")
    val holdEndMs: Int? = null,
    val smooth: Boolean? = null,
)

@Serializable(with = PhoneUiStepSerializer::class)
sealed interface PhoneUiStep {
    @Serializable
    data class CaptureTree(
        @SerialName("max_nodes")
        val maxNodes: Int? = null,
        @SerialName("include_non_interactive")
        val includeNonInteractive: Boolean? = null,
    ) : PhoneUiStep

    @Serializable
    data class ClickNode(
        val index: Int,
        @SerialName("long_click")
        val longClick: Boolean? = null,
    ) : PhoneUiStep

    @Serializable
    data class TapNode(
        val index: Int,
        @SerialName("long_click")
        val longClick: Boolean? = null,
        val count: Int? = null,
    ) : PhoneUiStep

    @Serializable
    data class SetText(
        val index: Int,
        val text: String,
        val submit: Boolean? = null,
    ) : PhoneUiStep

    @Serializable
    data class ScrollNode(
        val index: Int? = null,
        val direction: ScrollDirection,
    ) : PhoneUiStep

    @Serializable
    data class Tap(
        val x: Int,
        val y: Int,
        @SerialName("duration_ms")
        val durationMs: Int? = null,
        val count: Int? = null,
    ) : PhoneUiStep

    @Serializable
    data class Swipe(
        @SerialName("start_x")
        val startX: Int,
        @SerialName("start_y")
        val startY: Int,
        @SerialName("end_x")
        val endX: Int,
        @SerialName("end_y")
        val endY: Int,
        @SerialName("duration_ms")
        val durationMs: Int? = null,
    ) : PhoneUiStep

    @Serializable
    data class GesturePath(
        val strokes: List<GestureStroke>,
        @SerialName("pause_ms")
        val pauseMs: Int? = null,
        val simultaneous: Boolean? = null,
    ) : PhoneUiStep

    @Serializable
    data class Pinch(
        val x: Int,
        val y: Int,
        @SerialName("start_distance")
        val startDistance: Int,
        @SerialName("end_distance")
        val endDistance: Int,
        @SerialName("angle_deg")
        val angleDeg: Int? = null,
        @SerialName("rotation_deg")
        val rotationDeg: Int? = null,
        @SerialName("duration_ms")
        val durationMs: Int? = null,
    ) : PhoneUiStep

    @Serializable
    data class GlobalAction(
        val action: PhoneGlobalAction,
    ) : PhoneUiStep

    data object HideKeyboard : PhoneUiStep

    @Serializable
    data class WaitMs(
        val ms: Int,
    ) : PhoneUiStep

    @Serializable
    data class WaitForUi(
        @SerialName("text_contains")
        val textContains: String? = null,
        @SerialName("text_any")
        val textAny: List<String>? = null,
        @SerialName("text_absent")
        val textAbsent: String? = null,
        @SerialName("package_name")
        val packageName: String? = null,
        @SerialName("ime_visible")
        val imeVisible: Boolean? = null,
        @SerialName("timeout_ms")
        val timeoutMs: Int? = null,
    ) : PhoneUiStep
}

object PhoneUiStepSerializer : KSerializer<PhoneUiStep> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("PhoneUiStep")

    override fun deserialize(decoder: Decoder): PhoneUiStep {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("PhoneUiStepSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        return when (val op = obj["op"]?.jsonPrimitive?.contentOrNull.orEmpty()) {
            "capture_tree" -> InboundJson.decodeFromJsonElement(PhoneUiStep.CaptureTree.serializer(), obj)
            "click_node" -> InboundJson.decodeFromJsonElement(PhoneUiStep.ClickNode.serializer(), obj)
            "tap_node" -> InboundJson.decodeFromJsonElement(PhoneUiStep.TapNode.serializer(), obj)
            "set_text" -> InboundJson.decodeFromJsonElement(PhoneUiStep.SetText.serializer(), obj)
            "scroll_node" -> InboundJson.decodeFromJsonElement(PhoneUiStep.ScrollNode.serializer(), obj)
            "tap" -> InboundJson.decodeFromJsonElement(PhoneUiStep.Tap.serializer(), obj)
            "swipe" -> InboundJson.decodeFromJsonElement(PhoneUiStep.Swipe.serializer(), obj)
            "gesture_path" -> InboundJson.decodeFromJsonElement(PhoneUiStep.GesturePath.serializer(), obj)
            "pinch" -> InboundJson.decodeFromJsonElement(PhoneUiStep.Pinch.serializer(), obj)
            "global_action" -> InboundJson.decodeFromJsonElement(PhoneUiStep.GlobalAction.serializer(), obj)
            "hide_keyboard" -> PhoneUiStep.HideKeyboard
            "wait_ms" -> InboundJson.decodeFromJsonElement(PhoneUiStep.WaitMs.serializer(), obj)
            "wait_for_ui" -> InboundJson.decodeFromJsonElement(PhoneUiStep.WaitForUi.serializer(), obj)
            else -> throw SerializationException("Unknown PhoneUiStep op: '$op'")
        }
    }

    override fun serialize(encoder: Encoder, value: PhoneUiStep) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("PhoneUiStepSerializer requires a JSON encoder")
        val obj = when (value) {
            is PhoneUiStep.CaptureTree -> withTag("op", "capture_tree", buildJsonObject {
                value.maxNodes?.let { put("max_nodes", it) }
                value.includeNonInteractive?.let { put("include_non_interactive", it) }
            })
            is PhoneUiStep.ClickNode -> withTag("op", "click_node", buildJsonObject {
                put("index", value.index)
                value.longClick?.let { put("long_click", it) }
            })
            is PhoneUiStep.TapNode -> withTag("op", "tap_node", buildJsonObject {
                put("index", value.index)
                value.longClick?.let { put("long_click", it) }
                value.count?.let { put("count", it) }
            })
            is PhoneUiStep.SetText -> withTag("op", "set_text", buildJsonObject {
                put("index", value.index)
                put("text", value.text)
                value.submit?.let { put("submit", it) }
            })
            is PhoneUiStep.ScrollNode -> withTag("op", "scroll_node", buildJsonObject {
                value.index?.let { put("index", it) }
                put("direction", OutboundJson.encodeToJsonElement(ScrollDirection.serializer(), value.direction))
            })
            is PhoneUiStep.Tap -> withTag("op", "tap", buildJsonObject {
                put("x", value.x)
                put("y", value.y)
                value.durationMs?.let { put("duration_ms", it) }
                value.count?.let { put("count", it) }
            })
            is PhoneUiStep.Swipe -> withTag("op", "swipe", buildJsonObject {
                put("start_x", value.startX)
                put("start_y", value.startY)
                put("end_x", value.endX)
                put("end_y", value.endY)
                value.durationMs?.let { put("duration_ms", it) }
            })
            is PhoneUiStep.GesturePath -> withTag("op", "gesture_path", buildJsonObject {
                put(
                    "strokes",
                    buildJsonArray {
                        for (stroke in value.strokes) {
                            add(OutboundJson.encodeToJsonElement(GestureStroke.serializer(), stroke))
                        }
                    },
                )
                value.pauseMs?.let { put("pause_ms", it) }
                value.simultaneous?.let { put("simultaneous", it) }
            })
            is PhoneUiStep.Pinch -> withTag("op", "pinch", buildJsonObject {
                put("x", value.x)
                put("y", value.y)
                put("start_distance", value.startDistance)
                put("end_distance", value.endDistance)
                value.angleDeg?.let { put("angle_deg", it) }
                value.rotationDeg?.let { put("rotation_deg", it) }
                value.durationMs?.let { put("duration_ms", it) }
            })
            is PhoneUiStep.GlobalAction -> withTag("op", "global_action", buildJsonObject {
                put("action", OutboundJson.encodeToJsonElement(PhoneGlobalAction.serializer(), value.action))
            })
            PhoneUiStep.HideKeyboard -> buildJsonObject { put("op", "hide_keyboard") }
            is PhoneUiStep.WaitMs -> withTag("op", "wait_ms", buildJsonObject {
                put("ms", value.ms)
            })
            is PhoneUiStep.WaitForUi -> withTag("op", "wait_for_ui", buildJsonObject {
                value.textContains?.let { put("text_contains", it) }
                value.textAny?.let { list ->
                    put("text_any", buildJsonArray { list.forEach { add(JsonPrimitive(it)) } })
                }
                value.textAbsent?.let { put("text_absent", it) }
                value.packageName?.let { put("package_name", it) }
                value.imeVisible?.let { put("ime_visible", it) }
                value.timeoutMs?.let { put("timeout_ms", it) }
            })
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable(with = PhoneUiActionSerializer::class)
sealed interface PhoneUiAction {
    @Serializable
    data class CaptureTree(
        @SerialName("max_nodes")
        val maxNodes: Int? = null,
        @SerialName("include_non_interactive")
        val includeNonInteractive: Boolean? = null,
    ) : PhoneUiAction

    @Serializable
    data class ClickNode(
        val index: Int,
        @SerialName("long_click")
        val longClick: Boolean? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class TapNode(
        val index: Int,
        @SerialName("long_click")
        val longClick: Boolean? = null,
        val count: Int? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class SetText(
        val index: Int,
        val text: String,
        val submit: Boolean? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class ScrollNode(
        val index: Int? = null,
        val direction: ScrollDirection,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class Tap(
        val x: Int,
        val y: Int,
        @SerialName("duration_ms")
        val durationMs: Int? = null,
        val count: Int? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class Swipe(
        @SerialName("start_x")
        val startX: Int,
        @SerialName("start_y")
        val startY: Int,
        @SerialName("end_x")
        val endX: Int,
        @SerialName("end_y")
        val endY: Int,
        @SerialName("duration_ms")
        val durationMs: Int? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class GesturePath(
        val strokes: List<GestureStroke>,
        @SerialName("pause_ms")
        val pauseMs: Int? = null,
        val simultaneous: Boolean? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class Pinch(
        val x: Int,
        val y: Int,
        @SerialName("start_distance")
        val startDistance: Int,
        @SerialName("end_distance")
        val endDistance: Int,
        @SerialName("angle_deg")
        val angleDeg: Int? = null,
        @SerialName("rotation_deg")
        val rotationDeg: Int? = null,
        @SerialName("duration_ms")
        val durationMs: Int? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class GlobalAction(
        val action: PhoneGlobalAction,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class HideKeyboard(
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class WaitMs(
        val ms: Int,
    ) : PhoneUiAction

    @Serializable
    data class Screenshot(
        @SerialName("max_width")
        val maxWidth: Int? = null,
        val quality: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class WaitForUi(
        @SerialName("text_contains")
        val textContains: String? = null,
        @SerialName("text_any")
        val textAny: List<String>? = null,
        @SerialName("text_absent")
        val textAbsent: String? = null,
        @SerialName("package_name")
        val packageName: String? = null,
        @SerialName("ime_visible")
        val imeVisible: Boolean? = null,
        @SerialName("timeout_ms")
        val timeoutMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class Batch(
        val steps: List<PhoneUiStep>,
        @SerialName("stop_on_error")
        val stopOnError: Boolean? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
    ) : PhoneUiAction

    @Serializable
    data class ScrollCollect(
        val index: Int? = null,
        val direction: ScrollDirection? = null,
        @SerialName("max_swipes")
        val maxSwipes: Int? = null,
        @SerialName("swipe_percent")
        val swipePercent: Int? = null,
        @SerialName("settle_ms")
        val settleMs: Int? = null,
        @SerialName("stop_on_unchanged")
        val stopOnUnchanged: Int? = null,
        @SerialName("stop_when_text")
        val stopWhenText: String? = null,
        @SerialName("view_ids")
        val viewIds: List<String>? = null,
        @SerialName("return_tree")
        val returnTree: Boolean? = null,
    ) : PhoneUiAction
}

object PhoneUiActionSerializer : KSerializer<PhoneUiAction> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("PhoneUiAction")

    override fun deserialize(decoder: Decoder): PhoneUiAction {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("PhoneUiActionSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        return when (val op = obj["op"]?.jsonPrimitive?.contentOrNull.orEmpty()) {
            "capture_tree" -> InboundJson.decodeFromJsonElement(PhoneUiAction.CaptureTree.serializer(), obj)
            "click_node" -> InboundJson.decodeFromJsonElement(PhoneUiAction.ClickNode.serializer(), obj)
            "tap_node" -> InboundJson.decodeFromJsonElement(PhoneUiAction.TapNode.serializer(), obj)
            "set_text" -> InboundJson.decodeFromJsonElement(PhoneUiAction.SetText.serializer(), obj)
            "scroll_node" -> InboundJson.decodeFromJsonElement(PhoneUiAction.ScrollNode.serializer(), obj)
            "tap" -> InboundJson.decodeFromJsonElement(PhoneUiAction.Tap.serializer(), obj)
            "swipe" -> InboundJson.decodeFromJsonElement(PhoneUiAction.Swipe.serializer(), obj)
            "gesture_path" -> InboundJson.decodeFromJsonElement(PhoneUiAction.GesturePath.serializer(), obj)
            "pinch" -> InboundJson.decodeFromJsonElement(PhoneUiAction.Pinch.serializer(), obj)
            "global_action" -> InboundJson.decodeFromJsonElement(PhoneUiAction.GlobalAction.serializer(), obj)
            "hide_keyboard" -> InboundJson.decodeFromJsonElement(PhoneUiAction.HideKeyboard.serializer(), obj)
            "wait_ms" -> InboundJson.decodeFromJsonElement(PhoneUiAction.WaitMs.serializer(), obj)
            "screenshot" -> InboundJson.decodeFromJsonElement(PhoneUiAction.Screenshot.serializer(), obj)
            "wait_for_ui" -> InboundJson.decodeFromJsonElement(PhoneUiAction.WaitForUi.serializer(), obj)
            "batch" -> InboundJson.decodeFromJsonElement(PhoneUiAction.Batch.serializer(), obj)
            "scroll_collect" -> InboundJson.decodeFromJsonElement(PhoneUiAction.ScrollCollect.serializer(), obj)
            else -> throw SerializationException("Unknown PhoneUiAction op: '$op'")
        }
    }

    override fun serialize(encoder: Encoder, value: PhoneUiAction) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("PhoneUiActionSerializer requires a JSON encoder")
        val obj = when (value) {
            is PhoneUiAction.CaptureTree -> withTag("op", "capture_tree", buildJsonObject {
                value.maxNodes?.let { put("max_nodes", it) }
                value.includeNonInteractive?.let { put("include_non_interactive", it) }
            })
            is PhoneUiAction.ClickNode -> withTag("op", "click_node", buildJsonObject {
                put("index", value.index)
                value.longClick?.let { put("long_click", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.TapNode -> withTag("op", "tap_node", buildJsonObject {
                put("index", value.index)
                value.longClick?.let { put("long_click", it) }
                value.count?.let { put("count", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.SetText -> withTag("op", "set_text", buildJsonObject {
                put("index", value.index)
                put("text", value.text)
                value.submit?.let { put("submit", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.ScrollNode -> withTag("op", "scroll_node", buildJsonObject {
                value.index?.let { put("index", it) }
                put("direction", OutboundJson.encodeToJsonElement(ScrollDirection.serializer(), value.direction))
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.Tap -> withTag("op", "tap", buildJsonObject {
                put("x", value.x)
                put("y", value.y)
                value.durationMs?.let { put("duration_ms", it) }
                value.count?.let { put("count", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.Swipe -> withTag("op", "swipe", buildJsonObject {
                put("start_x", value.startX)
                put("start_y", value.startY)
                put("end_x", value.endX)
                put("end_y", value.endY)
                value.durationMs?.let { put("duration_ms", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.GesturePath -> withTag("op", "gesture_path", buildJsonObject {
                put(
                    "strokes",
                    buildJsonArray {
                        for (stroke in value.strokes) {
                            add(OutboundJson.encodeToJsonElement(GestureStroke.serializer(), stroke))
                        }
                    },
                )
                value.pauseMs?.let { put("pause_ms", it) }
                value.simultaneous?.let { put("simultaneous", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.Pinch -> withTag("op", "pinch", buildJsonObject {
                put("x", value.x)
                put("y", value.y)
                put("start_distance", value.startDistance)
                put("end_distance", value.endDistance)
                value.angleDeg?.let { put("angle_deg", it) }
                value.rotationDeg?.let { put("rotation_deg", it) }
                value.durationMs?.let { put("duration_ms", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.GlobalAction -> withTag("op", "global_action", buildJsonObject {
                put("action", OutboundJson.encodeToJsonElement(PhoneGlobalAction.serializer(), value.action))
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.HideKeyboard -> withTag("op", "hide_keyboard", buildJsonObject {
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.WaitMs -> withTag("op", "wait_ms", buildJsonObject {
                put("ms", value.ms)
            })
            is PhoneUiAction.Screenshot -> withTag("op", "screenshot", buildJsonObject {
                value.maxWidth?.let { put("max_width", it) }
                value.quality?.let { put("quality", it) }
            })
            is PhoneUiAction.WaitForUi -> withTag("op", "wait_for_ui", buildJsonObject {
                value.textContains?.let { put("text_contains", it) }
                value.textAny?.let { list ->
                    put("text_any", buildJsonArray { list.forEach { add(JsonPrimitive(it)) } })
                }
                value.textAbsent?.let { put("text_absent", it) }
                value.packageName?.let { put("package_name", it) }
                value.imeVisible?.let { put("ime_visible", it) }
                value.timeoutMs?.let { put("timeout_ms", it) }
            })
            is PhoneUiAction.Batch -> withTag("op", "batch", buildJsonObject {
                put(
                    "steps",
                    buildJsonArray {
                        for (step in value.steps) {
                            add(OutboundJson.encodeToJsonElement(PhoneUiStep.serializer(), step))
                        }
                    },
                )
                value.stopOnError?.let { put("stop_on_error", it) }
                value.returnTree?.let { put("return_tree", it) }
                value.settleMs?.let { put("settle_ms", it) }
            })
            is PhoneUiAction.ScrollCollect -> withTag("op", "scroll_collect", buildJsonObject {
                value.index?.let { put("index", it) }
                value.direction?.let {
                    put("direction", OutboundJson.encodeToJsonElement(ScrollDirection.serializer(), it))
                }
                value.maxSwipes?.let { put("max_swipes", it) }
                value.swipePercent?.let { put("swipe_percent", it) }
                value.settleMs?.let { put("settle_ms", it) }
                value.stopOnUnchanged?.let { put("stop_on_unchanged", it) }
                value.stopWhenText?.let { put("stop_when_text", it) }
                value.viewIds?.let { list ->
                    put("view_ids", buildJsonArray { list.forEach { add(JsonPrimitive(it)) } })
                }
                value.returnTree?.let { put("return_tree", it) }
            })
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable(with = NodeRpcSerializer::class)
sealed interface NodeRpc {
    @Serializable
    data class PhoneClock(
        val action: PhoneClockAction,
        val auth: NodeExecAuth,
    ) : NodeRpc

    @Serializable
    data class PhoneDevice(
        val action: PhoneDeviceAction,
        val auth: NodeExecAuth,
    ) : NodeRpc

    @Serializable
    data class PhoneNotifications(
        val action: PhoneNotificationAction,
        val auth: NodeExecAuth,
    ) : NodeRpc

    @Serializable
    data class PhoneUi(
        val action: PhoneUiAction,
        val auth: NodeExecAuth,
    ) : NodeRpc

    @Serializable
    data class ClipboardCopy(
        val text: String,
    ) : NodeRpc

    @Serializable
    data class OpenUrl(
        val url: String,
    ) : NodeRpc

    data class Unknown(
        val kind: String,
        val raw: JsonObject,
    ) : NodeRpc
}

object NodeRpcSerializer : KSerializer<NodeRpc> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("NodeRpc")

    override fun deserialize(decoder: Decoder): NodeRpc {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("NodeRpcSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        val kind = obj["kind"]?.jsonPrimitive?.contentOrNull.orEmpty()
        return when (kind) {
            "phone_clock" -> InboundJson.decodeFromJsonElement(NodeRpc.PhoneClock.serializer(), obj)
            "phone_device" -> InboundJson.decodeFromJsonElement(NodeRpc.PhoneDevice.serializer(), obj)
            "phone_notifications" -> InboundJson.decodeFromJsonElement(NodeRpc.PhoneNotifications.serializer(), obj)
            "phone_ui" -> InboundJson.decodeFromJsonElement(NodeRpc.PhoneUi.serializer(), obj)
            "clipboard_copy" -> InboundJson.decodeFromJsonElement(NodeRpc.ClipboardCopy.serializer(), obj)
            "open_url" -> InboundJson.decodeFromJsonElement(NodeRpc.OpenUrl.serializer(), obj)
            else -> NodeRpc.Unknown(kind = kind, raw = obj)
        }
    }

    override fun serialize(encoder: Encoder, value: NodeRpc) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("NodeRpcSerializer requires a JSON encoder")
        val obj = when (value) {
            is NodeRpc.PhoneClock -> withTag("kind", "phone_clock", buildJsonObject {
                put("action", OutboundJson.encodeToJsonElement(PhoneClockAction.serializer(), value.action))
                put("auth", OutboundJson.encodeToJsonElement(NodeExecAuth.serializer(), value.auth))
            })
            is NodeRpc.PhoneDevice -> withTag("kind", "phone_device", buildJsonObject {
                put("action", OutboundJson.encodeToJsonElement(PhoneDeviceAction.serializer(), value.action))
                put("auth", OutboundJson.encodeToJsonElement(NodeExecAuth.serializer(), value.auth))
            })
            is NodeRpc.PhoneNotifications -> withTag("kind", "phone_notifications", buildJsonObject {
                put("action", OutboundJson.encodeToJsonElement(PhoneNotificationAction.serializer(), value.action))
                put("auth", OutboundJson.encodeToJsonElement(NodeExecAuth.serializer(), value.auth))
            })
            is NodeRpc.PhoneUi -> withTag("kind", "phone_ui", buildJsonObject {
                put("action", OutboundJson.encodeToJsonElement(PhoneUiAction.serializer(), value.action))
                put("auth", OutboundJson.encodeToJsonElement(NodeExecAuth.serializer(), value.auth))
            })
            is NodeRpc.ClipboardCopy -> withTag("kind", "clipboard_copy", buildJsonObject {
                put("text", value.text)
            })
            is NodeRpc.OpenUrl -> withTag("kind", "open_url", buildJsonObject {
                put("url", value.url)
            })
            is NodeRpc.Unknown -> value.raw
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

@Serializable(with = NodeRpcResultSerializer::class)
sealed interface NodeRpcResult {
    data object Ok : NodeRpcResult

    @Serializable
    data class PhoneJson(
        val data: JsonElement,
    ) : NodeRpcResult

    @Serializable
    data class PhoneScreenshot(
        @SerialName("mime_type")
        val mimeType: String,
        @SerialName("data_base64")
        val dataBase64: String,
        val width: Int,
        val height: Int,
        @SerialName("screen_width")
        val screenWidth: Int? = null,
        @SerialName("screen_height")
        val screenHeight: Int? = null,
        @SerialName("package_name")
        val packageName: String? = null,
    ) : NodeRpcResult

    @Serializable
    data class Error(
        val code: NodeErrorCode,
        val message: String,
    ) : NodeRpcResult
}

object NodeRpcResultSerializer : KSerializer<NodeRpcResult> {
    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("NodeRpcResult")

    override fun deserialize(decoder: Decoder): NodeRpcResult {
        val jsonDecoder = decoder as? JsonDecoder
            ?: throw SerializationException("NodeRpcResultSerializer requires a JSON decoder")
        val obj = jsonDecoder.decodeJsonElement().jsonObject
        return when (val kind = obj["kind"]?.jsonPrimitive?.contentOrNull.orEmpty()) {
            "ok" -> NodeRpcResult.Ok
            "phone_json" -> InboundJson.decodeFromJsonElement(NodeRpcResult.PhoneJson.serializer(), obj)
            "phone_screenshot" -> InboundJson.decodeFromJsonElement(NodeRpcResult.PhoneScreenshot.serializer(), obj)
            "error" -> InboundJson.decodeFromJsonElement(NodeRpcResult.Error.serializer(), obj)
            else -> throw SerializationException("Unknown NodeRpcResult kind: '$kind'")
        }
    }

    override fun serialize(encoder: Encoder, value: NodeRpcResult) {
        val jsonEncoder = encoder as? JsonEncoder
            ?: throw SerializationException("NodeRpcResultSerializer requires a JSON encoder")
        val obj = when (value) {
            NodeRpcResult.Ok -> buildJsonObject { put("kind", "ok") }
            is NodeRpcResult.PhoneJson -> buildJsonObject {
                put("kind", "phone_json")
                put("data", value.data)
            }
            is NodeRpcResult.PhoneScreenshot -> buildJsonObject {
                put("kind", "phone_screenshot")
                put("mime_type", value.mimeType)
                put("data_base64", value.dataBase64)
                put("width", value.width)
                put("height", value.height)
                value.screenWidth?.let { put("screen_width", it) }
                value.screenHeight?.let { put("screen_height", it) }
                value.packageName?.let { put("package_name", it) }
            }
            is NodeRpcResult.Error -> buildJsonObject {
                put("kind", "error")
                put("code", OutboundJson.encodeToJsonElement(NodeErrorCode.serializer(), value.code))
                put("message", value.message)
            }
        }
        jsonEncoder.encodeJsonElement(obj)
    }
}

private fun withTag(tagKey: String, tagValue: String, fields: JsonObject): JsonObject = buildJsonObject {
    put(tagKey, tagValue)
    for ((k, v) in fields) {
        if (k != tagKey) put(k, v)
    }
}
