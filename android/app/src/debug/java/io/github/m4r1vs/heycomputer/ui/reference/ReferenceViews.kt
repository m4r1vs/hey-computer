package io.github.m4r1vs.heycomputer.ui.reference

import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.control.PhonePermissionsStatus
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.notify.ANSWER_ACTIONS
import io.github.m4r1vs.heycomputer.notify.TurnNotificationManager
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.ui.GalleryBackend
import io.github.m4r1vs.heycomputer.ui.main.PairingState
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.NodePresentation
import io.github.m4r1vs.heycomputer.wire.NodePresentationKind
import io.github.m4r1vs.heycomputer.wire.NotificationAction
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.io.IOException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableStateFlow

internal class MainReference(
    val route: MainRoute,
    val backend: ReferenceBackend = ReferenceBackend(),
    val isReady: Boolean = true,
    val pairing: PairingState = PairingState.None,
    val speech: SpeechController = ReferenceSpeech(),
) {
    val permissions = PhonePermissionsStatus(
        clockReady = isReady,
        accessibilityEnabled = isReady,
        notificationListenerEnabled = isReady,
        dndAccessGranted = isReady,
        writeSettingsGranted = isReady,
        isKeyguardLocked = false,
        notificationsGranted = isReady,
        promotedNotificationsAllowed = isReady,
    )
    val speechSupport = SpeechSupportStatus(
        available = true,
        installedLanguages = if (isReady) listOf("en-US", "de-DE") else listOf("en-US"),
        supportedLanguages = listOf("en-US", "de-DE"),
        pendingLanguages = emptyList(),
        resolvedLanguageTag = "en-US",
        needsDownload = false,
        configuredLanguages = listOf("en-US", "de-DE"),
        readyLanguages = if (isReady) listOf("en-US", "de-DE") else listOf("en-US"),
        missingLanguages = if (isReady) emptyList() else listOf("de-DE"),
    )
}

/** What a list or a thread does when it is loaded. */
internal enum class Loading { DONE, NEVER, FAILS, NEVER_AGAIN, FAILS_AGAIN, OLDER_NEVER, OLDER_FAILS }

internal class ReferenceBackend(
    enrollment: EnrollmentState = ENROLLED,
    connection: WsConnectionState = WsConnectionState.Connected("reference", DeviceRole.MOBILE),
    live: ActiveTurnSnapshot? = null,
    private val turns: List<TurnRecord> = ANSWERED,
    private val active: List<HistoryActiveThread> = ACTIVE,
    private val history: List<HistoryItem> = HISTORY,
    private val feed: Loading = Loading.DONE,
    private val thread: Loading = Loading.DONE,
) : HeyComputerBackend by GalleryBackend {
    override val enrollmentState = MutableStateFlow(enrollment)
    override val connectionState = MutableStateFlow(connection)
    override val activeTurn = MutableStateFlow(live)
    private var feedsFetched = 0

    override suspend fun fetchHistoryFeed(limit: Long): Result<Reply.HistoryFeed> {
        val isFirst = feedsFetched++ == 0
        if (feed == Loading.NEVER || feed == Loading.NEVER_AGAIN && !isFirst) awaitCancellation()
        if (feed == Loading.FAILS || feed == Loading.FAILS_AGAIN && !isFirst) return failure()
        return Result.success(Reply.HistoryFeed(nowMs = 0L, items = history, activeThreads = active))
    }

    override suspend fun fetchConversation(conversationId: Long, before: Long?, limit: Long): Result<LoadedTurns> {
        if (thread == Loading.NEVER || before != null && thread == Loading.OLDER_NEVER) awaitCancellation()
        if (thread == Loading.FAILS || before != null) return failure()
        return Result.success(
            LoadedTurns(turns, hasMore = thread == Loading.OLDER_NEVER || thread == Loading.OLDER_FAILS),
        )
    }

    override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> =
        Result.success(turns.firstOrNull { it.id == turnId })

    override fun attachToConversation(conversationId: Long) = Unit
    override fun clearActiveTurn() = Unit

    override suspend fun verifyConnection(): Result<DeviceRecord> =
        Result.failure(IOException("Timed out after 10 s"))

    override suspend fun renewCertificateIfNeeded(force: Boolean): Result<Unit> = Result.success(Unit)

    private fun <T> failure(): Result<T> = Result.failure(IOException("Cannot reach api.hc.example.com"))
}

/** Hears [partial] and goes on listening, or reports [error]. */
private class ReferenceSpeech(
    private val partial: String = "",
    private val error: String? = null,
) : SpeechController {
    override suspend fun checkSupport(preferredLanguageTag: String?) = SpeechSupportStatus(
        available = true,
        installedLanguages = listOf("en-US"),
        supportedLanguages = listOf("en-US"),
        pendingLanguages = emptyList(),
        resolvedLanguageTag = "en-US",
        needsDownload = false,
    )

    override fun startListening(
        languageTag: String,
        switchLanguages: List<String>,
        onEvent: (SpeechEvent) -> Unit,
    ) = onEvent(error?.let { SpeechEvent.Unavailable(it) } ?: SpeechEvent.PartialResult(partial))

    override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) =
        onEvent(SpeechEvent.ModelDownloading(languageTag, progressPercent = 42))

    override fun stopListening() = Unit
    override fun cancelListening() = Unit
    override fun release() = Unit
}

private const val THREAD = 7L
private const val PROMPT = "And if I take the bike instead, when do I have to leave?"
private const val TITLE = "When does the next train to the office leave?"
private const val PAIRING_LINK = "https://hc.example.com/pair#t=made-up-token-for-the-reference"

private val ENROLLED = EnrollmentState(
    dashboardBaseUrl = "https://hc.example.com",
    apiBaseUrl = "https://api.hc.example.com",
    deviceId = "dev_0123456789abcdef",
    deviceName = "My phone",
    activeKeyAlias = "none",
    certPem = "none",
    // 2030-01-01, 12:00 UTC.
    expiresAtMs = 1_893_499_200_000L,
)

private val NOTES = listOf(
    StatusNote(0L, StatusNoteKind.STATUS, "Reading the calendar"),
    StatusNote(1L, StatusNoteKind.NARRATION, "The first meeting is at 10:00, so 09:45 is the latest arrival."),
    StatusNote(2L, StatusNoteKind.QUESTION, "Is the usual station fine?", answer = "yes"),
)

private fun turn(
    id: Long,
    request: String,
    answer: String,
    status: TurnStatus = TurnStatus.COMPLETED,
    project: String? = null,
    notes: List<StatusNote> = emptyList(),
    widgets: Int = 0,
    error: String? = null,
) = TurnRecord(
    id = id,
    lane = Lane.THREAD,
    status = status,
    profile = if (project == null) "fast" else "deep",
    conversationId = THREAD,
    createdAtMs = id,
    request = request,
    answer = answer,
    projectSlug = project,
    statusNotes = notes,
    widgets = List(widgets) { WidgetSpec(id = "w$it", kind = "map", title = "Route") },
    errorMessage = error,
)

private val ANSWERED = listOf(
    turn(
        THREAD,
        TITLE,
        "The next one leaves at **08:52** from platform 3 and arrives at 09:21. " +
            "After that there is one every 20 minutes.",
    ),
    turn(
        THREAD + 1,
        PROMPT,
        "Leave by **08:55**. The ride takes about 40 minutes:\n\n" +
            "- 11 km, mostly along the river\n" +
            "- dry until noon, 9 °C\n\n" +
            "The [bike garage](https://example.com) at the office opens at 08:00.",
        project = "commute",
        notes = NOTES,
        widgets = 1,
    ),
)

private val RUNNING = ActiveTurnSnapshot(
    turnId = THREAD + 1,
    conversationId = THREAD,
    promptText = PROMPT,
    progressStatus = "Checking the weather",
    statusNotes = NOTES,
    streamedMarkdown = "Leave by **08:55**. The ride takes about 40 minutes, mostly along the river, and it",
)

private fun question(kind: QuestionKind) = PendingQuestion(
    question = when (kind) {
        QuestionKind.YES_NO -> "Shall I move the 10:00 meeting to 10:30, so that there is time for a shower?"
        QuestionKind.OPEN -> "Which address should I plan the ride from?"
    },
    kind = kind,
    askedAtMs = 1L,
)

private fun activeThread(
    id: Long,
    status: TurnStatus,
    title: String,
    elapsedSecs: Long,
    latestStatus: String? = null,
    question: PendingQuestion? = null,
) = HistoryActiveThread(
    id = id,
    conversationId = id,
    lane = Lane.THREAD,
    status = status,
    createdAtMs = 0L,
    elapsedSecs = elapsedSecs,
    title = title,
    request = title,
    origin = TurnOrigin.TYPED,
    latestStatus = latestStatus,
    pendingQuestion = question,
)

private val ACTIVE = listOf(
    activeThread(
        201L,
        TurnStatus.NEEDS_ATTENTION,
        "Plan the ride to the office for tomorrow",
        elapsedSecs = 184L,
        question = question(QuestionKind.YES_NO),
    ),
    activeThread(
        202L,
        TurnStatus.RUNNING,
        "Compare the three quotes for the kitchen and tell me which one leaves something out",
        elapsedSecs = 47L,
        latestStatus = "Reading quote-2.pdf",
    ),
    activeThread(203L, TurnStatus.QUEUED, "Back up the photos", elapsedSecs = 3L),
)

private fun historyItem(
    id: Long,
    title: String,
    turnCount: Long,
    age: String,
    request: String,
    answer: String,
    error: String? = null,
) = HistoryItem(
    id = id,
    conversationId = id,
    turnCount = turnCount,
    lane = Lane.THREAD,
    status = if (error == null) TurnStatus.COMPLETED else TurnStatus.FAILED,
    origin = TurnOrigin.TYPED,
    createdAtMs = 0L,
    createdLocal = "2026-01-01 12:00",
    createdDate = "2026-01-01",
    relativeTime = age,
    title = title,
    requestPreview = request,
    answerPreview = answer,
    widgetCount = 0L,
    hasAnswer = error == null,
    errorPreview = error,
)

private val HISTORY = listOf(
    historyItem(
        THREAD,
        TITLE,
        2L,
        "12 minutes ago",
        PROMPT,
        "Leave by 08:55. The ride takes about 40 minutes: 11 km, mostly along the river, dry until noon, 9 °C. " +
            "The bike garage at the office opens at 08:00.",
    ),
    historyItem(
        302L,
        "Turn the living room lights off at eleven",
        1L,
        "2 hours ago",
        "Turn the living room lights off at eleven",
        "",
        error = "The assistant did not answer within 10 minutes.",
    ),
    historyItem(
        303L,
        "What did I still want to buy?",
        5L,
        "yesterday",
        "Add oat milk",
        "Added. The list now has six things on it.",
    ),
    historyItem(
        304L,
        "Summarize the last three pull requests and say which one is the riskiest to merge before the holidays",
        3L,
        "3 days ago",
        "And who reviewed them?",
        "Two people reviewed the first one, nobody the other two.",
    ),
)

private val MARKDOWN = """
# Heading 1
## Heading 2
### Heading 3

A paragraph with **bold**, *italic*, ~~struck~~ and `inline code`, a [link](https://example.com), a footnote[^1] and inline math ${'$'}a^2 + b^2 = c^2${'$'}.

- A bullet
  - A bullet inside it
- Another bullet

1. First
2. Second

- [x] A task that is done
- [ ] A task that is open

> A quote, which can be longer than one line and then keeps its bar on the left.

> [!NOTE]
> A callout, with a title and a color for each of its kinds.

> [!WARNING]
> A warning.

| Train | Leaves | Arrives |
|:------|-------:|--------:|
| RE 1  |  08:52 |   09:21 |
| RE 1  |  09:12 |   09:41 |

```rust
fn main() {
    println!("Hello");
}
```

${'$'}${'$'}
\int_0^1 x^2 \, dx = \frac{1}{3}
${'$'}${'$'}

<details><summary>Something to open</summary>

The hidden part.

</details>

---

[^1]: The text of the footnote.
""".trim()

private fun thread(backend: ReferenceBackend, speech: SpeechController = ReferenceSpeech()) =
    MainReference(MainRoute.ThreadDetail(THREAD, TITLE), backend, speech = speech)

private fun live(snapshot: ActiveTurnSnapshot) =
    thread(ReferenceBackend(live = snapshot, turns = ANSWERED.take(1), active = emptyList()))

private fun pairing(state: PairingState, enrollment: EnrollmentState = ENROLLED) =
    MainReference(
        MainRoute.Setup,
        if (enrollment.isEnrolled) {
            ReferenceBackend(enrollment)
        } else {
            ReferenceBackend(enrollment, WsConnectionState.Disconnected)
        },
        pairing = state,
    )

/** Built for each activity, as they hold state. */
internal fun mainViews(): Map<String, MainReference> {
    val link = requireNotNull(PairingLink.parse(PAIRING_LINK))
    val offline = WsConnectionState.Error("Timed out")
    val revoked = ENROLLED.copy(revoked = true)
    val conversations = MainRoute.Conversations
    return mapOf(
        "conversations" to MainReference(conversations),
        "conversations-loading" to MainReference(conversations, ReferenceBackend(feed = Loading.NEVER)),
        "conversations-empty" to MainReference(
            conversations,
            ReferenceBackend(active = emptyList(), history = emptyList()),
        ),
        "conversations-error" to MainReference(
            conversations,
            ReferenceBackend(connection = offline, feed = Loading.FAILS),
        ),
        "conversations-stale" to MainReference(
            conversations,
            ReferenceBackend(connection = WsConnectionState.Connecting, feed = Loading.FAILS_AGAIN),
        ),
        "conversations-refreshing" to MainReference(conversations, ReferenceBackend(feed = Loading.NEVER_AGAIN)),
        "conversations-revoked" to MainReference(
            conversations,
            ReferenceBackend(enrollment = revoked, connection = WsConnectionState.Revoked),
        ),

        "thread" to thread(ReferenceBackend(active = emptyList())),
        "thread-new" to MainReference(MainRoute.ThreadDetail(null)),
        "thread-loading" to thread(ReferenceBackend(thread = Loading.NEVER)),
        "thread-error" to thread(ReferenceBackend(thread = Loading.FAILS)),
        "thread-older" to thread(ReferenceBackend(active = emptyList(), thread = Loading.OLDER_NEVER)),
        "thread-older-failed" to thread(ReferenceBackend(active = emptyList(), thread = Loading.OLDER_FAILS)),
        "thread-running" to live(RUNNING),
        "thread-thinking" to live(ActiveTurnSnapshot(turnId = THREAD + 1, conversationId = THREAD, promptText = PROMPT)),
        "thread-question" to live(
            RUNNING.copy(
                progressStatus = "Waiting for your answer",
                streamedMarkdown = "",
                pendingQuestion = question(QuestionKind.YES_NO),
            ),
        ),
        "thread-question-open" to live(
            RUNNING.copy(
                progressStatus = "Waiting for your answer",
                streamedMarkdown = "",
                pendingQuestion = question(QuestionKind.OPEN),
            ),
        ),
        "thread-stopped" to live(
            RUNNING.copy(isStreaming = false, errorMessage = "The live view ended. Refresh to see the answer."),
        ),
        "thread-revoked" to live(RUNNING.copy(isStreaming = false, streamedMarkdown = "", isRevoked = true)),
        "thread-failed" to thread(
            ReferenceBackend(
                active = emptyList(),
                turns = ANSWERED.take(1) +
                    turn(
                        THREAD + 1,
                        PROMPT,
                        "",
                        TurnStatus.FAILED,
                        error = "The assistant did not answer within 10 minutes.",
                    ) +
                    turn(THREAD + 2, "Try again, please", "", TurnStatus.QUEUED),
            ),
        ),
        "thread-dictation" to thread(
            ReferenceBackend(active = emptyList()),
            ReferenceSpeech(partial = "And what if it rains in the"),
        ),
        "thread-mic-error" to thread(
            ReferenceBackend(active = emptyList()),
            ReferenceSpeech(error = "On-device speech recognition is not available."),
        ),
        "thread-markdown" to thread(
            ReferenceBackend(
                active = emptyList(),
                turns = listOf(turn(THREAD, "Show me everything an answer can hold", MARKDOWN)),
            ),
        ),

        "setup-new" to MainReference(
            MainRoute.Setup,
            ReferenceBackend(EnrollmentState(), WsConnectionState.Disconnected),
            isReady = false,
        ),
        "setup-revoked" to MainReference(
            MainRoute.Setup,
            ReferenceBackend(revoked, WsConnectionState.Revoked),
            isReady = false,
        ),
        "setup" to MainReference(MainRoute.Setup),
        "setup-connecting" to MainReference(
            MainRoute.Setup,
            ReferenceBackend(connection = WsConnectionState.Connecting),
        ),

        "pairing-enroll" to pairing(PairingState.Asking(link), EnrollmentState()),
        "pairing-enrolling" to pairing(PairingState.Asking(link, isEnrolling = true), EnrollmentState()),
        "pairing-replace" to pairing(
            PairingState.Asking(link, error = "The token was already used."),
            ENROLLED.copy(dashboardBaseUrl = "https://old.example.com"),
        ),
        "pairing-invalid" to pairing(PairingState.InvalidLink),
    )
}

private val STREAMING = OverlayUiState.Streaming(
    promptText = PROMPT,
    turnId = THREAD + 1,
    conversationId = THREAD,
    progressStatus = "Checking the weather",
    statusNotes = NOTES,
    streamedMarkdown = RUNNING.streamedMarkdown,
)

internal val OVERLAYS: Map<String, OverlayUiState> = mapOf(
    "overlay-starting" to OverlayUiState.Listening(),
    "overlay-listening" to OverlayUiState.Listening(isReady = true, rmsDb = 2f),
    "overlay-hearing" to OverlayUiState.Listening(
        partialText = "When does the next train to the office",
        isReady = true,
        rmsDb = 8f,
        replyToTurnId = THREAD,
    ),
    "overlay-typing" to OverlayUiState.Editing(
        draftText = "When does the next train to the office leave",
        replyToTurnId = THREAD,
        infoBanner = "Didn't catch that — tap mic or type",
    ),
    "overlay-streaming" to STREAMING,
    "overlay-question" to STREAMING.copy(streamedMarkdown = "", pendingQuestion = question(QuestionKind.YES_NO)),
    "overlay-question-open" to STREAMING.copy(
        progressStatus = null,
        statusNotes = emptyList(),
        streamedMarkdown = "",
        pendingQuestion = question(QuestionKind.OPEN),
    ),
    "overlay-answer" to OverlayUiState.Completed(
        turnId = THREAD + 1,
        conversationId = THREAD,
        promptText = PROMPT,
        answerMarkdown = ANSWERED.last().answer,
        statusNotes = NOTES,
    ),
    "overlay-done" to OverlayUiState.LocalActionConfirmed(
        promptText = "Set a timer for ten minutes",
        headline = "10-minute timer set",
    ),
    "overlay-done-failed" to OverlayUiState.LocalActionConfirmed(
        promptText = "Set a timer for ten minutes",
        headline = "Couldn't complete action",
        detail = "No clock app can set a timer.",
        isError = true,
    ),
    "overlay-error" to OverlayUiState.Error(
        title = "Network error",
        detail = "Cannot reach api.hc.example.com",
    ),
    "overlay-revoked" to OverlayUiState.Error(
        title = "Device revoked",
        detail = "Enroll again to continue.",
        isRevoked = true,
    ),
    "overlay-not-enrolled" to OverlayUiState.NotEnrolled,
    "overlay-permission" to OverlayUiState.PermissionNeeded,
    "overlay-download" to OverlayUiState.ModelDownloading(
        languageTag = "de-DE",
        progressPercent = 42,
        statusText = "Downloading speech model (42%)…",
    ),
    "overlay-download-waiting" to OverlayUiState.ModelDownloading(languageTag = "de-DE"),
)

/** Each posts one notification through the manager the app uses. */
internal val NOTIFICATIONS: Map<String, (TurnNotificationManager) -> Unit> = mapOf(
    "notification-live" to { _ -> notifiedTurn.value = RUNNING },
    "notification-live-question" to { _ ->
        notifiedTurn.value = RUNNING.copy(pendingQuestion = question(QuestionKind.YES_NO))
    },
    "notification-answer" to { _ ->
        notifiedTurn.value = RUNNING.copy(
            streamedMarkdown = ANSWERED.last().answer,
            isStreaming = false,
            isCompleted = true,
        )
    },
    "notification-failed" to { _ ->
        notifiedTurn.value = RUNNING.copy(
            isStreaming = false,
            failReason = FailReason.TIMEOUT,
            errorMessage = "The assistant did not answer within 10 minutes.",
        )
    },
    "notification-question" to { manager ->
        manager.onServerPushPresent(
            eventId = "reference",
            conversationId = 201L,
            turnId = 201L,
            item = NodePresentation(
                title = "Plan the ride to the office for tomorrow",
                body = question(QuestionKind.YES_NO).question,
                actions = listOf(NotificationAction("yes", "Yes"), NotificationAction("no", "No")) +
                    ANSWER_ACTIONS.take(1),
                kind = NodePresentationKind.QUESTION,
            ),
        )
    },
)
