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
import io.github.m4r1vs.heycomputer.ui.main.filterActiveThreads
import io.github.m4r1vs.heycomputer.ui.main.filterHistoryItems
import io.github.m4r1vs.heycomputer.update.UpdateStatus
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.InputSource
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
import kotlin.math.sin
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

internal class MainReference(
    val route: MainRoute,
    val backend: HeyComputerBackend = ReferenceBackend(),
    val isReady: Boolean = true,
    val pairing: PairingState = PairingState.None,
    val speech: SpeechController = ReferenceSpeech(),
    private val speechError: String? = null,
    val update: UpdateStatus = UpdateStatus.UpToDate,
    /** Whether what is missing can be granted, for a recording. */
    private val isChanging: Boolean = false,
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
        packageInstallsAllowed = isReady,
    )
    val speechSupport = (speech as? ChangingSpeech)?.support(listOf("en-US", "de-DE")) ?: SpeechSupportStatus(
        available = true,
        installedLanguages = if (isReady) listOf("en-US", "de-DE") else listOf("en-US"),
        supportedLanguages = listOf("en-US", "de-DE"),
        pendingLanguages = emptyList(),
        resolvedLanguageTag = "en-US",
        needsDownload = false,
        configuredLanguages = listOf("en-US", "de-DE"),
        readyLanguages = if (isReady) listOf("en-US", "de-DE") else listOf("en-US"),
        missingLanguages = if (isReady) emptyList() else listOf("de-DE"),
        errorMessage = speechError,
    )

    fun phone() = ReferencePhone(this, isChanging)
}

/** What a list or a thread does when it is loaded. */
internal enum class Loading { DONE, NEVER, FAILS, NEVER_AGAIN, FAILS_AGAIN, OLDER_NEVER, OLDER_FAILS }

internal class ReferenceBackend(
    enrollment: EnrollmentState = ENROLLED,
    connection: WsConnectionState = WsConnectionState.Connected("reference", DeviceRole.MOBILE),
    live: ActiveTurnSnapshot? = null,
    private val turns: List<TurnRecord> = ANSWERED,
    active: List<HistoryActiveThread> = ACTIVE,
    private val history: List<HistoryItem> = HISTORY,
    private val feed: Loading = Loading.DONE,
    private val thread: Loading = Loading.DONE,
    script: String? = null,
) : HeyComputerBackend by GalleryBackend {
    override val enrollmentState = MutableStateFlow(enrollment)
    override val connectionState = MutableStateFlow(connection)
    override val activeTurn = MutableStateFlow(live)
    override val cachedHistoryFeed = MutableStateFlow(
        if (feed == Loading.DONE) {
            Reply.HistoryFeed(nowMs = 0L, items = history, activeThreads = active)
        } else {
            null
        },
    )
    private var active = active
    private var feedsFetched = 0
    private val question = script?.let { QuestionScript(activeTurn, MainScope(), it).apply { start(RUNNING) } }

    override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> =
        question?.answer() ?: failure()

    override suspend fun queueFollowUp(text: String, source: InputSource, replyToTurnId: Long): Result<Long> {
        delay(300)
        val id = (active.maxOfOrNull { it.id } ?: 400L) + 1
        active = active + activeThread(id, TurnStatus.QUEUED, text, elapsedSecs = 0L).copy(conversationId = THREAD)
        return Result.success(id)
    }

    override suspend fun removeQueued(turnId: Long): Result<Boolean> {
        active = active.filter { it.id != turnId }
        return Result.success(true)
    }

    override fun cachedConversation(conversationId: Long): LoadedTurns? =
        if (thread == Loading.DONE && turns.any { it.conversationId == conversationId }) {
            LoadedTurns(turns.filter { it.status == TurnStatus.COMPLETED }, hasMore = false)
        } else {
            null
        }

    override suspend fun fetchHistoryFeed(limit: Long, query: String?): Result<Reply.HistoryFeed> {
        val isFirst = feedsFetched++ == 0
        if (feed == Loading.NEVER || feed == Loading.NEVER_AGAIN && !isFirst) awaitCancellation()
        if (feed == Loading.FAILS || feed == Loading.FAILS_AGAIN && !isFirst) return failure()
        val normalizedQuery = query?.trim()?.takeIf { it.isNotEmpty() }
        val filteredItems = if (normalizedQuery != null) filterHistoryItems(history, normalizedQuery) else history
        val filteredActive = if (normalizedQuery != null) filterActiveThreads(active, normalizedQuery) else active
        return Result.success(
            Reply.HistoryFeed(nowMs = 0L, items = filteredItems, activeThreads = filteredActive),
        )
    }

    override suspend fun fetchConversation(conversationId: Long, before: Long?, limit: Long): Result<LoadedTurns> {
        if (thread == Loading.NEVER || before != null && thread == Loading.OLDER_NEVER) awaitCancellation()
        if (thread == Loading.FAILS || before != null) return failure()
        return Result.success(
            LoadedTurns(
                // As the server does it.
                turns.filter { it.status == TurnStatus.COMPLETED },
                hasMore = thread == Loading.OLDER_NEVER || thread == Loading.OLDER_FAILS,
            ),
        )
    }

    override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> =
        Result.success(turns.firstOrNull { it.id == turnId })

    override fun attachToConversation(conversationId: Long) = Unit
    override fun clearActiveTurn() = Unit

    private var answering: Job? = null

    /** As the server does it: the turn gets its number a little later, and its conversation with the answer. */
    override fun startAsk(
        text: String,
        source: InputSource,
        replyToTurnId: Long?,
        forceNew: Boolean,
        isNudge: Boolean,
        onSettled: (isAccepted: Boolean) -> Unit,
    ) {
        answering?.cancel()
        val turnId = maxOf(turns.maxOfOrNull { it.id } ?: THREAD, activeTurn.value?.turnId ?: THREAD) + 1
        val start = ActiveTurnSnapshot(promptText = text)
        activeTurn.value = start
        answering = MainScope().launch {
            delay(300)
            val accepted = start.copy(turnId = turnId, progressStatus = "Thinking…")
            activeTurn.value = accepted
            delay(4_000)
            activeTurn.value = accepted.copy(
                conversationId = replyToTurnId?.let { THREAD } ?: turnId,
                progressStatus = null,
                streamedMarkdown = "Then **leave at 8:35**: the train at 8:52 gets you there in time.",
                isStreaming = false,
                isCompleted = true,
            )
        }
    }

    override suspend fun verifyConnection(): Result<DeviceRecord> =
        Result.failure(IOException("Timed out after 10 s"))

    override suspend fun enroll(dashboardUrl: String, apiUrl: String, token: String): Result<DeviceRecord> {
        delay(1_200)
        if (token == "used") return Result.failure(IOException("The token was already used."))
        enrollmentState.value = ENROLLED
        connectionState.value = WsConnectionState.Connected("reference", DeviceRole.MOBILE)
        return Result.success(
            DeviceRecord(
                id = ENROLLED.deviceId,
                name = ENROLLED.deviceName,
                role = DeviceRole.MOBILE,
                online = true,
                locked = false,
                createdAt = 0L,
            ),
        )
    }

    override suspend fun unenroll() {
        enrollmentState.value = EnrollmentState()
        connectionState.value = WsConnectionState.Disconnected
    }

    override suspend fun setPreferredLanguageTag(tag: String) =
        enrollmentState.update { it.copy(preferredLanguageTag = tag) }

    override suspend fun setRemoteControlEnabled(enabled: Boolean) =
        enrollmentState.update { it.copy(remoteControlEnabled = enabled) }

    override suspend fun setHapticsEnabled(enabled: Boolean) =
        enrollmentState.update { it.copy(hapticsEnabled = enabled) }

    override suspend fun setAutoUpdateEnabled(enabled: Boolean) =
        enrollmentState.update { it.copy(autoUpdateEnabled = enabled) }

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

internal val ENROLLED = EnrollmentState(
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

internal fun activeThread(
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

private val FAILED_LAST = historyItem(
    id = THREAD + 1,
    title = "When does the next train to the office leave?",
    turnCount = 2L,
    minutesAgo = 12,
    request = PROMPT,
    answer = "",
    error = "Computer did not answer within 10 minutes.",
).copy(conversationId = THREAD)

internal fun historyItem(
    id: Long,
    title: String,
    turnCount: Long,
    minutesAgo: Long,
    request: String,
    answer: String,
    error: String? = null,
    isUnseen: Boolean = false,
) = HistoryItem(
    id = id,
    conversationId = id,
    turnCount = turnCount,
    lane = Lane.THREAD,
    status = if (error == null) TurnStatus.COMPLETED else TurnStatus.FAILED,
    origin = TurnOrigin.TYPED,
    createdAtMs = System.currentTimeMillis() - minutesAgo * 60_000L,
    createdLocal = "2026-01-01 12:00",
    createdDate = "2026-01-01",
    relativeTime = "",
    title = title,
    requestPreview = request,
    answerPreview = answer,
    widgetCount = 0L,
    hasAnswer = error == null,
    errorPreview = error,
    unseen = isUnseen,
    failed = error != null,
)

internal val HISTORY = listOf(
    historyItem(
        THREAD,
        TITLE,
        2L,
        12L,
        PROMPT,
        "Leave by 08:55. The ride takes about 40 minutes: 11 km, mostly along the river, dry until noon, 9 °C. " +
            "The bike garage at the office opens at 08:00.",
        isUnseen = true,
    ),
    historyItem(
        305L,
        "How long do soft-boiled eggs take?",
        1L,
        35L,
        "How long do soft-boiled eggs take?",
        "Six minutes, if they come from the fridge into boiling water.",
    ),
    historyItem(
        302L,
        "Turn the living room lights off at eleven",
        1L,
        130L,
        "Turn the living room lights off at eleven",
        "",
        error = "Computer did not answer within 10 minutes.",
    ),
    historyItem(
        303L,
        "What did I still want to buy?",
        5L,
        24L * 60L,
        "Add oat milk",
        "Added. The list now has six things on it.",
    ),
    historyItem(
        304L,
        "Summarize the last three pull requests and say which one is the riskiest to merge before the holidays",
        3L,
        3L * 24L * 60L,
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

private const val LONG_QUESTION = "The meeting at 10:00 has eleven people in it, and three of them have no other " +
    "time today. Shall I move it to 10:30 anyway, write to those three that the notes will follow in the afternoon, " +
    "and put the shower and the way to the office into the calendar as well?"

/** Built for each activity, as they hold state. */
internal fun mainViews(): Map<String, MainReference> {
    val link = requireNotNull(PairingLink.parse(PAIRING_LINK))
    val offline = WsConnectionState.Error("Timed out")
    val revoked = ENROLLED.copy(revoked = true)
    val conversations = MainRoute.Conversations
    return mapOf(
        "conversations" to MainReference(conversations),
        "conversations-live" to MainReference(conversations, LiveFeedBackend()),
        "conversations-elsewhere" to MainReference(
            conversations,
            LiveFeedBackend(isAnsweredElsewhere = true, question = LONG_QUESTION),
        ),
        "conversations-two-questions" to MainReference(conversations, LiveFeedBackend(asksTwice = true)),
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
        "thread-loading" to thread(ReferenceBackend(thread = Loading.NEVER)),
        "thread-error" to thread(ReferenceBackend(thread = Loading.FAILS)),
        "thread-older" to thread(ReferenceBackend(active = emptyList(), thread = Loading.OLDER_NEVER)),
        "thread-older-failed" to thread(ReferenceBackend(active = emptyList(), thread = Loading.OLDER_FAILS)),
        "thread-running" to live(RUNNING),
        "thread-waiting" to thread(
            ReferenceBackend(
                live = RUNNING,
                turns = ANSWERED.take(1),
                active = listOf(
                    activeThread(401L, TurnStatus.QUEUED, "And put the way home into the calendar", elapsedSecs = 9L),
                    activeThread(402L, TurnStatus.QUEUED, "Does the garage take the cargo bike too?", elapsedSecs = 4L),
                ).map { it.copy(conversationId = THREAD) },
            ),
        ),
        "thread-running-offline" to thread(
            ReferenceBackend(
                connection = WsConnectionState.Connecting,
                live = RUNNING,
                turns = ANSWERED.take(1),
                active = emptyList(),
            ),
        ),
        "thread-thinking" to live(ActiveTurnSnapshot(turnId = THREAD + 1, conversationId = THREAD, promptText = PROMPT)),
        "thread-question" to live(
            RUNNING.copy(
                progressStatus = "Needs your input",
                streamedMarkdown = "",
                pendingQuestion = question(QuestionKind.YES_NO),
            ),
        ),
        "thread-question-open" to live(
            RUNNING.copy(
                progressStatus = "Needs your input",
                streamedMarkdown = "",
                pendingQuestion = question(QuestionKind.OPEN),
            ),
        ),
        "thread-question-demo" to thread(
            // Only made when it is asked for: it runs from then on.
            ReferenceBackend(
                turns = ANSWERED.take(1),
                active = emptyList(),
                script = questionScript.takeIf(String::isNotEmpty),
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
                        error = "Computer did not answer within 10 minutes.",
                    ),
                history = listOf(FAILED_LAST),
            ),
        ),
        "thread-dictation" to thread(
            ReferenceBackend(active = emptyList()),
            ReferenceSpeech(partial = "And what if it rains in the"),
        ),
        "thread-speaking" to thread(
            ReferenceBackend(active = emptyList()),
            SpokenSpeech(MainScope(), "And what if it rains in the morning, is there a bus that gets me there before ten"),
        ),
        "thread-speaking-failed" to thread(
            ReferenceBackend(active = emptyList()),
            SpokenSpeech(MainScope(), "And what if", "On-device speech recognition is not available on this device."),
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
        "setup-open" to MainReference(MainRoute.Setup, speech = ChangingSpeech(), isChanging = true),
        "setup-trouble" to MainReference(
            MainRoute.Setup,
            ReferenceBackend(
                ENROLLED.copy(expiresAtMs = System.currentTimeMillis() + 3L * 86_400_000L, remoteControlEnabled = false),
                WsConnectionState.Error("Cannot reach api.hc.example.com"),
            ),
            isReady = false,
            update = UpdateStatus.Failed("Not enough storage for the download"),
            speechError = "The recognizer does not answer.",
        ),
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
            errorMessage = "Computer did not answer within 10 minutes.",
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

/**
 * Interactive debug backend for `overlay-orb-demo`: pre-populates the picker with [ACTIVE] and
 * [HISTORY], serves tailored Markdown per conversation (instant after hover prefetch), and streams
 * live progress or questions when attaching to active threads. A new request takes [thinkMs].
 */
internal class OrbDemoBackend(
    private val scope: CoroutineScope,
    private val thinkMs: Long = 220L,
) : HeyComputerBackend by GalleryBackend {
    override val enrollmentState = MutableStateFlow(ENROLLED)
    override val connectionState = MutableStateFlow<WsConnectionState>(
        WsConnectionState.Connected("orb-demo", DeviceRole.MOBILE),
    )
    override val activeTurn = MutableStateFlow<ActiveTurnSnapshot?>(null)
    override val cachedHistoryFeed = MutableStateFlow<Reply.HistoryFeed?>(
        Reply.HistoryFeed(nowMs = 0L, items = HISTORY, activeThreads = ACTIVE),
    )

    private val prefetched = HashSet<Long>()
    private var liveJob: Job? = null
    private var nextTurnId = 900L
    private var question: QuestionScript? = null

    /** What each new request turns into, as in [QuestionScript]; without one it is answered at once. */
    var script: String? = null

    fun ask(prompt: String, script: String) {
        liveJob?.cancel()
        val turn = ActiveTurnSnapshot(turnId = nextTurnId++, conversationId = THREAD, promptText = prompt)
        question = QuestionScript(activeTurn, scope, script).apply { start(turn) }
    }

    private val turnsByConversation: Map<Long, List<TurnRecord>> = mapOf(
        THREAD to ANSWERED,
        201L to listOf(
            demoTurn(
                id = 201L,
                conversationId = 201L,
                request = "Plan the ride to the office for tomorrow",
                answer = "",
                status = TurnStatus.NEEDS_ATTENTION,
                notes = NOTES,
            ),
        ),
        202L to listOf(
            demoTurn(
                id = 202L,
                conversationId = 202L,
                request = "Compare the three quotes for the kitchen and tell me which one leaves something out",
                answer = "",
                status = TurnStatus.RUNNING,
                notes = listOf(
                    StatusNote(0L, StatusNoteKind.STATUS, "Opened quote-1.pdf and quote-2.pdf"),
                    StatusNote(1L, StatusNoteKind.NARRATION, "Checking line items for electrical rough-in and demolition."),
                ),
            ),
        ),
        203L to listOf(
            demoTurn(
                id = 203L,
                conversationId = 203L,
                request = "Back up the photos",
                answer = "",
                status = TurnStatus.QUEUED,
            ),
        ),
        302L to listOf(
            demoTurn(
                id = 302L,
                conversationId = 302L,
                request = "Turn the living room lights off at eleven",
                answer = "",
                status = TurnStatus.FAILED,
                error = "Computer did not answer within 10 minutes.",
            ),
        ),
        303L to listOf(
            demoTurn(
                id = 303L,
                conversationId = 303L,
                request = "Add oat milk",
                answer = "Added **oat milk** to your shopping list. You now have six items:\n\n" +
                    "- Sourdough bread\n" +
                    "- Oat milk *(barista)*\n" +
                    "- Cherry tomatoes\n" +
                    "- Espresso beans\n" +
                    "- Olive oil\n" +
                    "- Basil",
                notes = listOf(
                    StatusNote(0L, StatusNoteKind.STATUS, "Updated Shopping.md in vault"),
                ),
            ),
        ),
        304L to listOf(
            demoTurn(
                id = 304L,
                conversationId = 304L,
                request = "And who reviewed them?",
                answer = "Two people approved **#418 (mTLS session renewal)**, while the other two have no reviews yet:\n\n" +
                    "1. **#418** — Reviewed by Hannah & Lukas *(low risk)*\n" +
                    "2. **#421** — Unreviewed: touches SQLite migration ordering *(highest risk before the holidays)*\n" +
                    "3. **#423** — Unreviewed: Compose layout polish",
                notes = listOf(
                    StatusNote(0L, StatusNoteKind.STATUS, "Checked GitHub PR reviews"),
                ),
            ),
        ),
    )

    override fun cachedConversation(conversationId: Long): LoadedTurns? {
        if (conversationId !in prefetched) return null
        val turns = turnsByConversation[conversationId] ?: return null
        return LoadedTurns(turns, hasMore = false)
    }

    override suspend fun fetchHistoryFeed(limit: Long, query: String?): Result<Reply.HistoryFeed> {
        val base = cachedHistoryFeed.value
            ?: Reply.HistoryFeed(nowMs = 0L, items = HISTORY, activeThreads = ACTIVE)
        val normalizedQuery = query?.trim()?.takeIf { it.isNotEmpty() } ?: return Result.success(base)
        return Result.success(
            base.copy(
                items = filterHistoryItems(base.items, normalizedQuery),
                activeThreads = filterActiveThreads(base.activeThreads, normalizedQuery),
            ),
        )
    }

    override suspend fun fetchConversation(
        conversationId: Long,
        before: Long?,
        limit: Long,
    ): Result<LoadedTurns> {
        if (conversationId !in prefetched) {
            delay(80L)
            prefetched.add(conversationId)
        }
        val turns = turnsByConversation[conversationId].orEmpty()
        return Result.success(LoadedTurns(turns.takeLast(limit.toInt()), hasMore = false))
    }

    override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> {
        delay(60L)
        return Result.success(turnsByConversation.values.flatten().firstOrNull { it.id == turnId })
    }

    override fun attachToConversation(conversationId: Long) {
        liveJob?.cancel()
        when (conversationId) {
            201L -> {
                activeTurn.value = ActiveTurnSnapshot(
                    turnId = 201L,
                    conversationId = 201L,
                    promptText = "Plan the ride to the office for tomorrow",
                    progressStatus = "Waiting for your answer",
                    statusNotes = NOTES,
                    streamedMarkdown = "",
                    pendingQuestion = question(QuestionKind.YES_NO),
                    isStreaming = true,
                )
            }

            202L -> {
                val base = ActiveTurnSnapshot(
                    turnId = 202L,
                    conversationId = 202L,
                    promptText = "Compare the three quotes for the kitchen and tell me which one leaves something out",
                    progressStatus = "Reading quote-2.pdf",
                    statusNotes = listOf(
                        StatusNote(0L, StatusNoteKind.STATUS, "Opened quote-1.pdf and quote-2.pdf"),
                        StatusNote(1L, StatusNoteKind.NARRATION, "Quote B omits under-cabinet wiring and haul-away."),
                    ),
                    streamedMarkdown = "Comparing the three kitchen quotes:\n\n" +
                        "- **Quote A** includes demolition, electrical rough-in, and countertop fitting.\n" +
                        "- **Quote B** leaves out under-cabinet lighting and plumbing relocation.",
                    isStreaming = true,
                )
                activeTurn.value = base
                liveJob = scope.launch {
                    val tail = "\n- **Quote C** bundles everything, but marks appliance hookup as time-and-materials."
                    for (i in 1..tail.length step 8) {
                        delay(110L)
                        activeTurn.value = base.copy(
                            progressStatus = "Summarizing differences",
                            streamedMarkdown = base.streamedMarkdown + tail.take(i),
                        )
                    }
                    activeTurn.value = base.copy(
                        progressStatus = null,
                        streamedMarkdown = base.streamedMarkdown + tail,
                        isStreaming = false,
                        isCompleted = true,
                    )
                }
            }

            else -> {
                activeTurn.value = RUNNING.copy(conversationId = conversationId)
            }
        }
    }

    override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> {
        question?.let { return it.answer() }
        liveJob?.cancel()
        val current = activeTurn.value ?: return Result.success(Unit)
        val replyText = if (answer.equals("yes", ignoreCase = true)) {
            "Moved the **10:00 sync** to **10:30** so you have time for a shower after the 40-minute ride."
        } else {
            "Kept the **10:00 sync** as scheduled. Plan to leave by **08:50** to arrive comfortably."
        }
        activeTurn.value = current.copy(
            progressStatus = "Updating calendar",
            pendingQuestion = null,
            streamedMarkdown = "",
            isStreaming = true,
        )
        liveJob = scope.launch {
            delay(maxOf(280L, thinkMs))
            activeTurn.value = current.copy(
                progressStatus = null,
                pendingQuestion = null,
                streamedMarkdown = replyText,
                isStreaming = false,
                isCompleted = true,
            )
        }
        return Result.success(Unit)
    }

    override fun startAsk(
        text: String,
        source: InputSource,
        replyToTurnId: Long?,
        forceNew: Boolean,
        isNudge: Boolean,
        onSettled: (isAccepted: Boolean) -> Unit,
    ) {
        question = null
        script?.let { return ask(text, it) }
        liveJob?.cancel()
        val turnId = nextTurnId++
        val start = ActiveTurnSnapshot(
            turnId = turnId,
            conversationId = THREAD,
            promptText = text,
            progressStatus = "Thinking…",
            isStreaming = true,
        )
        activeTurn.value = start
        liveJob = scope.launch {
            val full = "Got it — **$text**.\n\nEverything is lined up and ready whenever you want to continue."
            delay(thinkMs)
            for (len in 10..full.length step 12) {
                activeTurn.value = start.copy(
                    progressStatus = "Writing answer",
                    streamedMarkdown = full.take(len),
                )
                delay(70L)
            }
            activeTurn.value = start.copy(
                progressStatus = null,
                streamedMarkdown = full,
                isStreaming = false,
                isCompleted = true,
            )
        }
    }

    override suspend fun cancelTurn(turnId: Long): Result<Unit> {
        liveJob?.cancel()
        activeTurn.value = activeTurn.value?.copy(
            isStreaming = false,
            failReason = FailReason.CANCELLED,
        )
        return Result.success(Unit)
    }

    override fun clearActiveTurn() {
        liveJob?.cancel()
        activeTurn.value = null
    }

    private fun demoTurn(
        id: Long,
        conversationId: Long,
        request: String,
        answer: String,
        status: TurnStatus = TurnStatus.COMPLETED,
        notes: List<StatusNote> = emptyList(),
        error: String? = null,
    ) = TurnRecord(
        id = id,
        lane = Lane.THREAD,
        status = status,
        profile = "fast",
        conversationId = conversationId,
        createdAtMs = id,
        request = request,
        answer = answer,
        statusNotes = notes,
        errorMessage = error,
    )
}

/**
 * Calm mock speech controller for `overlay-orb-demo`: stays gently listening with low ambient RMS
 * wobble and never auto-submits synthetic transcripts while the user tests orb gestures.
 */
internal class CalmDemoSpeech(private val scope: CoroutineScope) : SpeechController {
    private var ambientJob: Job? = null

    override suspend fun checkSupport(preferredLanguageTag: String?) = SpeechSupportStatus(
        available = true,
        installedLanguages = listOf("en-US"),
        supportedLanguages = listOf("en-US"),
        pendingLanguages = emptyList(),
        resolvedLanguageTag = "en-US",
        needsDownload = false,
        configuredLanguages = listOf("en-US"),
        readyLanguages = listOf("en-US"),
    )

    override fun startListening(
        languageTag: String,
        switchLanguages: List<String>,
        onEvent: (SpeechEvent) -> Unit,
    ) {
        ambientJob?.cancel()
        onEvent(SpeechEvent.Ready)
        ambientJob = scope.launch {
            var tick = 0
            while (isActive) {
                val rms = 1.2f + 1.8f * sin(tick * 0.45f)
                onEvent(SpeechEvent.RmsChanged(rms))
                tick++
                delay(120L)
            }
        }
    }

    override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) = Unit

    override fun stopListening() {
        ambientJob?.cancel()
        ambientJob = null
    }

    override fun cancelListening() {
        ambientJob?.cancel()
        ambientJob = null
    }

    override fun release() {
        ambientJob?.cancel()
        ambientJob = null
    }
}
