package io.github.m4r1vs.heycomputer.data

import io.github.m4r1vs.heycomputer.control.FinishedTurnSummary
import io.github.m4r1vs.heycomputer.crypto.MtlsKeyProvider
import io.github.m4r1vs.heycomputer.net.ApiResult
import io.github.m4r1vs.heycomputer.net.ConnectionRenewedException
import io.github.m4r1vs.heycomputer.net.DeviceRevokedException
import io.github.m4r1vs.heycomputer.net.EnrollmentApi
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.HttpClientProvider
import io.github.m4r1vs.heycomputer.net.WidgetPictures
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.widget.CardActionException
import io.github.m4r1vs.heycomputer.widget.CardCall
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.EnrollRequest
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.InboxMessage
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.OriginContext
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.Request
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.TurnWidget
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.firstOrNull
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

data class ActiveTurnSnapshot(
    val turnId: Long? = null,
    val conversationId: Long? = null,
    val promptText: String,
    val progressStatus: String? = null,
    val statusNotes: List<StatusNote> = emptyList(),
    val streamedMarkdown: String = "",
    /** In the order they came. One can be here before the text that holds its slot. */
    val widgets: List<WidgetSpec> = emptyList(),
    val pendingQuestion: PendingQuestion? = null,
    /** The last question that is not asked any more, unless it was this phone that answered it. */
    val clearedQuestion: ClearedQuestion? = null,
    val isStreaming: Boolean = true,
    val isCompleted: Boolean = false,
    val failReason: FailReason? = null,
    val errorMessage: String? = null,
    val isRevoked: Boolean = false,
    val startedAtMs: Long = System.currentTimeMillis(),
    /** The card whose control has started this turn. The [promptText] then is only the name of that. */
    val startedBy: CardKey? = null,
    /** Follow-ups from any device that wait for its end, the oldest first. */
    val waiting: List<InboxMessage> = emptyList(),
    /** Those that it has taken in since, which stay below it. */
    val takenIn: List<InboxMessage> = emptyList(),
) {
    /**
     * Whether something of it can still be seen or answered live. A view that broke off keeps its question, but
     * nothing more will be heard of it.
     */
    val isLive: Boolean
        get() = isStreaming || pendingQuestion != null && failReason == null && errorMessage == null && !isRevoked
}

/** @property answer the one that counts, from whichever device, or why there is none. */
data class ClearedQuestion(val question: PendingQuestion, val answer: String)

internal const val NO_CONNECTION = "No connection"

private const val NO_ANSWER = "No answer came"

/** How long a card waits. The daemon may need 28 s, if it has to wake a player before that plays. */
private const val CARD_ACTION_LIMIT_MS = 40_000L

private const val FETCH_LIMIT_MS = 30_000L

private const val TAKE_UP_PAUSE_MS = 1_000L

/** Somebody has opened the app and waits for a screen. */
private const val LOOK_UP_MS = 3_000L

private val NO_CHANGED_CARDS = MutableSharedFlow<List<TurnWidget>>()

interface HeyComputerBackend {
    val enrollmentState: StateFlow<EnrollmentState>
    val connectionState: StateFlow<WsConnectionState>
    val activeTurn: StateFlow<ActiveTurnSnapshot?>
    val cachedHistoryFeed: StateFlow<Reply.HistoryFeed?>

    fun cachedConversation(conversationId: Long): LoadedTurns? = null

    fun startAsk(
        text: String,
        source: InputSource,
        replyToTurnId: Long? = null,
        forceNew: Boolean = false,
        /** Steers the turn that runs in the conversation of [replyToTurnId] at once, instead of waiting for its end. */
        isNudge: Boolean = false,
        /** Called once: when the server accepts it, or when it is over without that, as far as this phone knows. */
        onSettled: (isAccepted: Boolean) -> Unit = {},
    )

    fun attachToConversation(conversationId: Long)

    /** Cards that the daemon has changed since their turns were loaded. */
    val changedCards: SharedFlow<List<TurnWidget>> get() = NO_CHANGED_CARDS

    /**
     * Has the daemon do what a control of a card is for. Null if that has started a turn, which is the [activeTurn]
     * then. Without a connection it fails at once: what is on the card may be out of date when there is one again.
     */
    suspend fun runCardAction(call: CardCall): Reply.WidgetActionResult? =
        throw CardActionException(NO_CONNECTION, isAnswerLost = false)

    /** Shows the cards of a turn as the daemon has them now. */
    suspend fun refreshCards(turnId: Long) = Unit

    suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit>

    suspend fun cancelTurn(turnId: Long): Result<Unit>

    /**
     * Has [text] wait for the end of the turn that runs in the conversation of [replyToTurnId]. The result is the id
     * of its own turn. The [activeTurn] stays the one that runs.
     */
    suspend fun queueFollowUp(text: String, source: InputSource, replyToTurnId: Long): Result<Long> =
        Result.failure(IOException(NO_CONNECTION))

    /** False if the turn had begun before it could be taken back, or was taken in by the one that runs. */
    suspend fun removeQueued(turnId: Long): Result<Boolean> = Result.failure(IOException(NO_CONNECTION))

    /** A person has [turnId] in front of them, and with it all before it in [conversationId]. Nobody waits for it. */
    fun markSeen(conversationId: Long?, turnId: Long) = Unit

    /** Also of a turn that the server has not named the conversation of yet. Null if that cannot be found out soon. */
    suspend fun conversationOfActiveTurn(): Long? {
        val active = activeTurn.value ?: return null
        active.conversationId?.let { return it }
        val turnId = active.turnId ?: return null
        return withTimeoutOrNull(LOOK_UP_MS) { fetchTurn(turnId).getOrNull()?.conversationId }
    }

    fun clearActiveTurn()

    suspend fun fetchHistoryFeed(
        limit: Long = 50,
        query: String? = null,
    ): Result<Reply.HistoryFeed>

    /** The newest [limit] turns that are over, of those older than the turn [before] if it is given. */
    suspend fun fetchConversation(
        conversationId: Long,
        before: Long? = null,
        limit: Long = LoadedTurns.PAGE_SIZE,
    ): Result<LoadedTurns>

    suspend fun fetchTurn(turnId: Long): Result<TurnRecord?>

    suspend fun fetchStatus(): Result<Reply.Status>

    /** A blank [apiUrl] is derived from [dashboardUrl]. */
    suspend fun enroll(dashboardUrl: String, apiUrl: String, token: String): Result<DeviceRecord>

    suspend fun verifyConnection(): Result<DeviceRecord>

    suspend fun renewCertificateIfNeeded(force: Boolean = false): Result<Unit>

    suspend fun unenroll()

    suspend fun setPreferredLanguageTag(tag: String)

    suspend fun setRemoteControlEnabled(enabled: Boolean)

    suspend fun setHapticsEnabled(enabled: Boolean)

    suspend fun setAutoUpdateEnabled(enabled: Boolean)
}

class HeyComputerRepository(
    private val applicationScope: CoroutineScope,
    private val store: EnrollmentStore,
    private val keyProvider: MtlsKeyProvider,
    private val httpClientProvider: HttpClientProvider,
    private val enrollmentApi: EnrollmentApi,
    private val wsClient: HeyComputerWsClient,
    private val widgetPictures: WidgetPictures = WidgetPictures(),
    private val deviceModel: String = "Android",
    private val nowMs: () -> Long = System::currentTimeMillis,
    /** What was known of the server is forgotten, because there is another one now or none. */
    private val onForgetServer: () -> Unit = {},
) : HeyComputerBackend {
    override val enrollmentState: StateFlow<EnrollmentState> = store.state
    override val connectionState: StateFlow<WsConnectionState> = wsClient.connectionState

    private val _activeTurn = MutableStateFlow<ActiveTurnSnapshot?>(null)
    override val activeTurn: StateFlow<ActiveTurnSnapshot?> = _activeTurn.asStateFlow()

    private val _cachedHistoryFeed = MutableStateFlow<Reply.HistoryFeed?>(null)
    override val cachedHistoryFeed: StateFlow<Reply.HistoryFeed?> = _cachedHistoryFeed.asStateFlow()

    private val conversationCache = object : LinkedHashMap<Long, LoadedTurns>(
        MAX_CACHED_CONVERSATIONS + 1,
        0.75f,
        true,
    ) {
        override fun removeEldestEntry(eldest: Map.Entry<Long, LoadedTurns>): Boolean =
            size > MAX_CACHED_CONVERSATIONS
    }

    private val renewMutex = Mutex()
    private var nextRenewAllowedAtMs: Long = 0L
    private var activeTurnJob: Job? = null

    override fun cachedConversation(conversationId: Long): LoadedTurns? =
        synchronized(conversationCache) {
            conversationCache[conversationId]
        }

    init {
        applicationScope.launch {
            store.state.collect { state ->
                if (state.isEnrolled) {
                    val wsUrl = UrlNormalizer.deriveWsUrl(state.apiBaseUrl)
                    val client = try {
                        httpClientProvider.mtlsClientFor(state.activeKeyAlias, state.certPem)
                    } catch (_: Exception) {
                        null
                    }
                    if (client != null) {
                        wsClient.start(wsUrl, client)
                    } else {
                        wsClient.stop()
                    }
                } else {
                    wsClient.stop()
                }
            }
        }
    }

    override fun startAsk(
        text: String,
        source: InputSource,
        replyToTurnId: Long?,
        forceNew: Boolean,
        isNudge: Boolean,
        onSettled: (isAccepted: Boolean) -> Unit,
    ) {
        activeTurnJob?.cancel()
        val trimmed = text.trim()
        val currentEnrollment = store.state.value
        _activeTurn.value = ActiveTurnSnapshot(
            promptText = trimmed,
            isStreaming = true,
            startedAtMs = nowMs(),
        )

        val request = Request.Ask(
            text = trimmed,
            new = forceNew,
            source = source,
            replyTo = replyToTurnId,
            interrupt = isNudge && replyToTurnId != null,
            stream = true,
            origin = OriginContext(
                deviceId = currentEnrollment.deviceId.ifBlank { null },
                platform = "android",
            ),
        )

        activeTurnJob = applicationScope.launch {
            var isAccepted = false
            try {
                wsClient.sendRequest(request, cancelOnFlowClose = false).collect { reply ->
                    if (reply is Reply.Accepted && !isAccepted) {
                        isAccepted = true
                        onSettled(true)
                    }
                    applyTurnReply(reply)
                }
            } catch (e: DeviceRevokedException) {
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        isRevoked = true,
                        errorMessage = e.message,
                    )
                }
                handleRevocation()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                if (e is ConnectionRenewedException && takeUpAgain()) return@launch
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        errorMessage = e.message ?: "Request failed",
                    )
                }
            } finally {
                if (!isAccepted) onSettled(false)
            }
        }
    }

    private val _changedCards = MutableSharedFlow<List<TurnWidget>>(extraBufferCapacity = 16)
    override val changedCards: SharedFlow<List<TurnWidget>> = _changedCards.asSharedFlow()

    override suspend fun runCardAction(call: CardCall): Reply.WidgetActionResult? {
        if (connectionState.value !is WsConnectionState.Connected) {
            throw CardActionException(NO_CONNECTION, isAnswerLost = false)
        }
        val answer = CompletableDeferred<Reply.WidgetActionResult?>()
        // The turn goes on when whoever asked for it is gone.
        applicationScope.launch {
            // Set while a turn that was started here is the active one.
            var startedAtMs: Long? = null
            fun fail(message: String, isRevoked: Boolean = false) {
                answer.completeExceptionally(CardActionException(message, isAnswerLost = true))
                _activeTurn.update { current ->
                    val isThisOne = startedAtMs != null && current?.startedAtMs == startedAtMs
                    if (current == null || !isThisOne || !current.isStreaming) return@update current
                    current.copy(isStreaming = false, isRevoked = isRevoked, errorMessage = message)
                }
            }
            try {
                wsClient.sendRequest(call.request, cancelOnFlowClose = false).collect { reply ->
                    when {
                        reply is Reply.WidgetActionResult -> {
                            showChangedCards(reply.widgets)
                            val before = reply.startedTurn?.takeIf { reply.repeated && startedAtMs == null }
                            if (before != null) showStartedTurn(before, call)
                            answer.complete(reply.takeIf { before == null })
                        }

                        reply is Reply.Accepted -> {
                            activeTurnJob?.cancel()
                            activeTurnJob = coroutineContext[Job]
                            _activeTurn.value = ActiveTurnSnapshot(
                                turnId = reply.id,
                                conversationId = call.conversationId,
                                promptText = call.label,
                                startedBy = call.key,
                                isStreaming = true,
                                startedAtMs = nowMs().also { startedAtMs = it },
                            )
                            answer.complete(null)
                        }

                        startedAtMs != null -> applyTurnReply(reply)

                        reply is Reply.Error ->
                            answer.completeExceptionally(CardActionException(reply.message, isAnswerLost = false))
                    }
                }
                fail(NO_ANSWER)
            } catch (e: DeviceRevokedException) {
                fail(e.message.orEmpty(), isRevoked = true)
                handleRevocation()
            } catch (e: CancellationException) {
                answer.cancel()
                throw e
            } catch (e: Throwable) {
                val isRunning = startedAtMs != null && _activeTurn.value?.startedAtMs == startedAtMs
                if (e is ConnectionRenewedException && isRunning && takeUpAgain()) return@launch
                fail(e.message ?: "Request failed")
            }
        }
        return withTimeoutOrNull(CARD_ACTION_LIMIT_MS) { Answered(answer.await()) }.let {
            if (it == null) throw CardActionException(NO_ANSWER, isAnswerLost = true)
            it.result
        }
    }

    private class Answered(val result: Reply.WidgetActionResult?)

    override suspend fun refreshCards(turnId: Long) {
        val turn = withTimeoutOrNull(FETCH_LIMIT_MS) { fetchTurn(turnId).getOrNull() } ?: return
        showChangedCards(turn.widgets.map { TurnWidget(turn.id, it) })
    }

    /** For a press that the daemon has had before, and that has started a turn then. */
    private fun showStartedTurn(turnId: Long, call: CardCall) {
        activeTurnJob?.cancel()
        _activeTurn.value = ActiveTurnSnapshot(
            turnId = turnId,
            conversationId = call.conversationId,
            promptText = call.label,
            startedBy = call.key,
            startedAtMs = nowMs(),
        )
        activeTurnJob = applicationScope.launch {
            if (!takeUpAgain()) endStream("The live view ended. Refresh to see the answer.")
        }
    }

    /**
     * Goes on with the active turn over a new connection. Nothing is sent again: the turn runs on at the daemon, or
     * its answer is there by now. False if that cannot be found out.
     */
    private suspend fun takeUpAgain(): Boolean {
        while (true) {
            val lost = _activeTurn.value ?: return false
            val turnId = lost.turnId ?: return false
            val turn = withTimeoutOrNull(FETCH_LIMIT_MS) { fetchTurn(turnId).getOrNull() } ?: return false
            when (turn.status) {
                // The server refuses to attach to a turn that has not started.
                TurnStatus.QUEUED -> Unit
                TurnStatus.RUNNING, TurnStatus.NEEDS_ATTENTION -> try {
                    if (follow(turn.conversationId, lost)) return true
                } catch (_: ConnectionRenewedException) {
                    // Once more.
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    return false
                }
                TurnStatus.COMPLETED, TurnStatus.SUPPRESSED, TurnStatus.FAILED, TurnStatus.CANCELLED -> {
                    val wasCancelled = turn.status == TurnStatus.CANCELLED
                    val isFailed = wasCancelled || turn.status == TurnStatus.FAILED
                    _activeTurn.value = lost.copy(
                        conversationId = turn.conversationId,
                        progressStatus = null,
                        statusNotes = turn.statusNotes,
                        streamedMarkdown = turn.answer,
                        widgets = turn.widgets,
                        pendingQuestion = null,
                        isStreaming = false,
                        isCompleted = !isFailed,
                        failReason = if (wasCancelled) FailReason.CANCELLED else null,
                        errorMessage = if (isFailed) turn.errorMessage ?: "Request failed" else null,
                    )
                    return true
                }
            }
            delay(TAKE_UP_PAUSE_MS)
        }
    }

    /** What a person asked for. If a card has started the turn, its request is text for the agent only. */
    private suspend fun showRequest(running: Reply.ThreadSnapshot) {
        val turn = withTimeoutOrNull(FETCH_LIMIT_MS) { fetchTurn(running.turnId).getOrNull() }
        if (turn?.startedByAction != null) return
        _activeTurn.update { if (it?.turnId == running.turnId) it.copy(promptText = running.request) else it }
    }

    private fun endStream(message: String) = _activeTurn.update { current ->
        if (current?.isStreaming == true) current.copy(isStreaming = false, errorMessage = message) else current
    }

    private fun showChangedCards(changed: List<TurnWidget>) {
        if (changed.isEmpty()) return
        _activeTurn.update { it?.copy(widgets = it.widgets.withCards(it.turnId, changed)) }
        synchronized(conversationCache) {
            for (entry in conversationCache.entries) entry.setValue(entry.value.withCards(changed))
        }
        _changedCards.tryEmit(changed)
    }

    override fun attachToConversation(conversationId: Long) {
        activeTurnJob?.cancel()
        _activeTurn.value = ActiveTurnSnapshot(
            conversationId = conversationId,
            promptText = "",
            isStreaming = true,
            startedAtMs = nowMs(),
            // They stay on the screen until the server has told which of them runs now.
            waiting = _activeTurn.value?.takeIf { it.conversationId == conversationId }?.waiting.orEmpty(),
        )

        activeTurnJob = applicationScope.launch {
            try {
                follow(conversationId, lost = null)
            } catch (e: DeviceRevokedException) {
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        isRevoked = true,
                        errorMessage = e.message,
                    )
                }
                handleRevocation()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                if (e is ConnectionRenewedException && takeUpAgain()) return@launch
                _activeTurn.update { current ->
                    current?.copy(
                        isStreaming = false,
                        errorMessage = e.message ?: "Failed to attach to conversation",
                    )
                }
            }
        }
    }

    /**
     * Shows the turn that runs in a conversation until it ends. [lost] is what was known of it before the connection
     * was another one. False if the server refuses because the turn has ended meanwhile, which is only for that case.
     */
    private suspend fun follow(conversationId: Long, lost: ActiveTurnSnapshot?): Boolean {
        var isAttached = false
        var isRefused = false
        wsClient.sendRequest(
            Request.Attach(conversationId = conversationId),
            cancelOnFlowClose = true,
        ).collect { reply ->
            when {
                reply is Reply.ThreadSnapshot -> {
                    isAttached = true
                    val before = lost?.takeIf { it.turnId == reply.turnId }
                    _activeTurn.value = ActiveTurnSnapshot(
                        turnId = reply.turnId,
                        conversationId = reply.conversationId,
                        promptText = before?.promptText.orEmpty(),
                        startedBy = before?.startedBy,
                        progressStatus = reply.progress,
                        statusNotes = reply.statusNotes,
                        streamedMarkdown = reply.textSoFar,
                        widgets = reply.widgets,
                        pendingQuestion = reply.pendingQuestion,
                        isStreaming = true,
                        isCompleted = false,
                        startedAtMs = before?.startedAtMs ?: nowMs(),
                        waiting = reply.queuedMessages,
                    )
                    // Not here: the replies of the turn would wait for it.
                    if (before == null) applicationScope.launch { showRequest(reply) }
                }

                reply is Reply.Error && lost != null && !isAttached -> isRefused = true

                else -> applyTurnReply(reply)
            }
        }
        if (isRefused) return false
        // The server may end an attached stream without a last reply.
        endStream("The live view ended. Refresh to see the answer.")
        return true
    }

    /** The replies of the turn that runs in a conversation, until it ends. [activeTurn] is not involved. */
    fun followConversation(conversationId: Long): Flow<Reply> =
        wsClient.sendRequest(Request.Attach(conversationId = conversationId))

    /**
     * Populates [activeTurn] with a completed or failed phone-controlled turn
     * (e.g. one started from a desktop host) so the assistant overlay card can
     * open directly onto its result.
     */
    fun showCompletedTurn(summary: FinishedTurnSummary) {
        val current = _activeTurn.value
        if (
            current != null &&
            current.turnId == summary.turnId &&
            (current.isCompleted || current.errorMessage != null)
        ) {
            return
        }
        activeTurnJob?.cancel()
        activeTurnJob = null
        val isFailed = summary.errorMessage != null
        _activeTurn.value = ActiveTurnSnapshot(
            turnId = summary.turnId,
            conversationId = summary.conversationId,
            promptText = summary.promptText,
            statusNotes = summary.statusNotes,
            streamedMarkdown = summary.answerMarkdown,
            widgets = summary.widgets,
            isStreaming = false,
            isCompleted = !isFailed,
            errorMessage = summary.errorMessage,
        )
    }

    override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> {
        val asked = _activeTurn.value?.takeIf { it.conversationId == conversationId }?.pendingQuestion
        return try {
            val reply = wsClient.sendRequest(
                Request.AnswerQuestion(conversationId = conversationId, answer = answer),
            ).firstOrNull()
            when (reply) {
                is Reply.Ok -> {
                    _activeTurn.update { current ->
                        // Computer can already have asked the next one.
                        if (current?.conversationId == conversationId && current.pendingQuestion == asked) {
                            current.copy(pendingQuestion = null)
                        } else {
                            current
                        }
                    }
                    Result.success(Unit)
                }

                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                null -> Result.failure(IOException("No reply received for answer_question"))
                else -> Result.success(Unit)
            }
        } catch (e: DeviceRevokedException) {
            handleRevocation()
            Result.failure(e)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            Result.failure(e)
        }
    }

    override suspend fun cancelTurn(turnId: Long): Result<Unit> =
        try {
            val reply = wsClient.sendRequest(
                Request.Cancel(id = turnId),
            ).firstOrNull()
            when (reply) {
                is Reply.Cancelled, is Reply.Ok -> {
                    _activeTurn.update { current ->
                        if (current != null && (current.turnId == null || current.turnId == turnId)) {
                            current.copy(
                                isStreaming = false,
                                failReason = FailReason.CANCELLED,
                            )
                        } else {
                            current
                        }
                    }
                    Result.success(Unit)
                }

                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                null -> Result.failure(IOException("No reply received for cancel"))
                else -> Result.success(Unit)
            }
        } catch (e: DeviceRevokedException) {
            handleRevocation()
            Result.failure(e)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            Result.failure(e)
        }

    override suspend fun queueFollowUp(text: String, source: InputSource, replyToTurnId: Long): Result<Long> {
        val request = Request.Ask(
            text = text.trim(),
            source = source,
            replyTo = replyToTurnId,
            // Left as soon as it is accepted, and the turn goes on without it. An ask without a stream belongs to the
            // machine that the server runs on, which would read the answer to a dictated one aloud.
            stream = true,
            origin = OriginContext(
                deviceId = store.state.value.deviceId.ifBlank { null },
                platform = "android",
            ),
        )
        // It goes also when the screen that it was written on does not stay.
        return applicationScope.async {
            singleReplyRequest(request) { reply ->
                when (reply) {
                    is Reply.Accepted -> Result.success(reply.id)
                    is Reply.Error -> Result.failure(IOException(reply.message))
                    is Reply.Failed -> Result.failure(IOException(reply.message))
                    else -> Result.failure(IOException("Unexpected reply type: $reply"))
                }
            }
        }.await()
    }

    override suspend fun removeQueued(turnId: Long): Result<Boolean> =
        singleReplyRequest(Request.Cancel(id = turnId)) { reply ->
            when (reply) {
                is Reply.Cancelled -> Result.success(reply.id != null)
                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                else -> Result.failure(IOException("Unexpected reply type: $reply"))
            }
        }

    override fun markSeen(conversationId: Long?, turnId: Long) {
        _cachedHistoryFeed.update { feed ->
            feed?.copy(
                items = feed.items.map { item ->
                    val isThis = item.conversationId == conversationId && item.id <= turnId
                    if (isThis && item.unseen) item.copy(unseen = false) else item
                },
            )
        }
        applicationScope.launch { singleReplyRequest(Request.TurnSeen(id = turnId)) { Result.success(Unit) } }
    }

    override fun clearActiveTurn() {
        activeTurnJob?.cancel()
        activeTurnJob = null
        _activeTurn.value = null
    }

    override suspend fun fetchHistoryFeed(
        limit: Long,
        query: String?,
    ): Result<Reply.HistoryFeed> {
        val normalizedQuery = query?.trim()?.takeIf { it.isNotEmpty() }
        return singleReplyRequest(Request.HistoryFeed(limit = limit, query = normalizedQuery, includeFailed = true)) { reply ->
            when (reply) {
                is Reply.HistoryFeed -> {
                    // Filtered searches must never overwrite the unfiltered conversation cache.
                    if (normalizedQuery == null) {
                        updateCachedHistoryFeed(reply, limit)
                    }
                    Result.success(reply)
                }

                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                else -> Result.failure(IOException("Unexpected reply type: $reply"))
            }
        }
    }

    override suspend fun fetchConversation(
        conversationId: Long,
        before: Long?,
        limit: Long,
    ): Result<LoadedTurns> =
        singleReplyRequest(
            Request.ConversationGet(id = conversationId, before = before, limit = limit),
        ) { reply ->
            when (reply) {
                is Reply.Conversation -> {
                    val loaded = LoadedTurns(reply.turns, reply.hasMore)
                    if (before == null) {
                        cacheConversation(conversationId, loaded)
                    }
                    Result.success(loaded)
                }

                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                else -> Result.failure(IOException("Unexpected reply type: $reply"))
            }
        }

    override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> =
        singleReplyRequest(Request.TurnGet(id = turnId)) { reply ->
            when (reply) {
                is Reply.Turn -> Result.success(reply.turn)
                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                else -> Result.failure(IOException("Unexpected reply type: $reply"))
            }
        }

    override suspend fun fetchStatus(): Result<Reply.Status> =
        singleReplyRequest(Request.Status) { reply ->
            when (reply) {
                is Reply.Status -> Result.success(reply)
                is Reply.Error -> Result.failure(IOException(reply.message))
                is Reply.Failed -> Result.failure(IOException(reply.message))
                else -> Result.failure(IOException("Unexpected reply type: $reply"))
            }
        }

    override suspend fun enroll(
        dashboardUrl: String,
        apiUrl: String,
        token: String,
    ): Result<DeviceRecord> {
        val normDash = UrlNormalizer.normalizeBaseUrl(dashboardUrl)
            .getOrElse { return Result.failure(it) }
        val normApi = UrlNormalizer.normalizeBaseUrl(apiUrl.ifBlank { UrlNormalizer.suggestApiUrl(normDash) })
            .getOrElse { return Result.failure(it) }
        val trimmedToken = token.trim()
        if (trimmedToken.isEmpty()) {
            return Result.failure(IllegalArgumentException("Enrollment token cannot be empty"))
        }
        // A renewal that finished later would write the old server's certificate over the new
        // enrollment.
        return renewMutex.withLock { enrollWithNewKey(normDash, normApi, trimmedToken) }
    }

    /**
     * Nothing is stored before the server has accepted the new certificate, so a failure at any point
     * leaves an existing enrollment as it was.
     */
    private suspend fun enrollWithNewKey(
        dashboardUrl: String,
        apiUrl: String,
        token: String,
    ): Result<DeviceRecord> {
        val staging = try {
            keyProvider.generateStagingKeyPair()
        } catch (e: Throwable) {
            return Result.failure(e)
        }

        var saved = false
        try {
            val csrPem = keyProvider.buildCsrPem(staging.alias)
            val response = enrollmentApi.enroll(
                dashboardBaseUrl = dashboardUrl,
                request = EnrollRequest(
                    token = token,
                    csrPem = csrPem,
                    platform = "android",
                ),
            ).getOrElse { return Result.failure(it) }

            val client = httpClientProvider.mtlsClientFor(staging.alias, response.certPem)
            val record = when (val whoami = enrollmentApi.whoami(apiUrl, client)) {
                is ApiResult.Success -> whoami.value
                is ApiResult.Revoked -> return enrollmentNotConfirmed(apiUrl, whoami.message)
                is ApiResult.Unauthorized -> return enrollmentNotConfirmed(apiUrl, whoami.message)
                is ApiResult.Failure -> return enrollmentNotConfirmed(apiUrl, whoami.message)
            }

            // A cancellation between these steps could leave settings that name a deleted key.
            withContext(NonCancellable) {
                val previousAlias = store.state.value.activeKeyAlias
                store.saveEnrollment(
                    dashboardBaseUrl = dashboardUrl,
                    apiBaseUrl = apiUrl,
                    deviceId = response.deviceId,
                    deviceName = record.name.ifBlank { deviceModel },
                    activeKeyAlias = staging.alias,
                    certPem = response.certPem,
                    caCertPem = response.caCertPem,
                    caFingerprint = response.caFingerprint,
                    expiresAtMs = response.expiresAtMs,
                )
                saved = true
                // Nothing asked of the previous server may still be sent to this one.
                clearActiveTurn()
                clearCaches()
                wsClient.stop()
                wsClient.reconnectWith(UrlNormalizer.deriveWsUrl(apiUrl), client)
                if (previousAlias.isNotBlank()) {
                    httpClientProvider.evictMtlsClient(previousAlias)
                    safeDeleteKey(previousAlias)
                }
                nextRenewAllowedAtMs = 0L
            }
            return Result.success(record)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            return Result.failure(e)
        } finally {
            if (!saved) {
                httpClientProvider.evictMtlsClient(staging.alias)
                safeDeleteKey(staging.alias)
            }
        }
    }

    private fun enrollmentNotConfirmed(apiUrl: String, message: String): Result<DeviceRecord> =
        Result.failure(
            IOException("$apiUrl did not confirm the enrollment ($message). The token is used up; create a new one."),
        )

    /** Null if there was no answer. */
    suspend fun cardPicture(request: Request.WidgetPicture): Reply.WidgetPicture? {
        val before = store.state.value
        cardPicture(request, before)?.let { return it }
        // A new certificate ends whatever is on its way with the old one.
        val now = store.state.value
        val isRenewed = now.activeKeyAlias != before.activeKeyAlias && now.apiBaseUrl == before.apiBaseUrl
        return if (isRenewed) cardPicture(request, now) else null
    }

    private suspend fun cardPicture(request: Request.WidgetPicture, state: EnrollmentState): Reply.WidgetPicture? {
        if (!state.isEnrolled) return null
        return widgetPictures.ask(
            state.apiBaseUrl,
            client = { httpClientProvider.mtlsClientFor(state.activeKeyAlias, state.certPem) },
            request,
        )
    }

    override suspend fun verifyConnection(): Result<DeviceRecord> {
        val state = store.state.value
        if (!state.isEnrolled) {
            return Result.failure(IllegalStateException("Device is not enrolled"))
        }
        val client = try {
            httpClientProvider.mtlsClientFor(state.activeKeyAlias, state.certPem)
        } catch (e: Throwable) {
            return Result.failure(e)
        }
        return when (val result = enrollmentApi.whoami(state.apiBaseUrl, client)) {
            is ApiResult.Success -> {
                val record = result.value
                if (record.name.isNotBlank() && record.name != state.deviceName) {
                    store.updateDeviceName(record.name)
                }
                Result.success(record)
            }

            is ApiResult.Revoked -> {
                handleRevocation()
                Result.failure(DeviceRevokedException(result.message))
            }

            is ApiResult.Unauthorized -> Result.failure(IOException(result.message))
            is ApiResult.Failure -> Result.failure(IOException(result.message))
        }
    }

    override suspend fun renewCertificateIfNeeded(force: Boolean): Result<Unit> =
        renewMutex.withLock {
            val state = store.state.value
            if (!state.isEnrolled) {
                return@withLock Result.success(Unit)
            }
            val now = nowMs()
            if (!force) {
                if (now < nextRenewAllowedAtMs) {
                    return@withLock Result.success(Unit)
                }
                if (state.expiresAtMs > 0L && (state.expiresAtMs - now) > RENEWAL_WINDOW_MS) {
                    return@withLock Result.success(Unit)
                }
            }

            val currentClient = try {
                httpClientProvider.mtlsClientFor(state.activeKeyAlias, state.certPem)
            } catch (e: Throwable) {
                nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                return@withLock Result.failure(e)
            }

            val staging = try {
                keyProvider.generateStagingKeyPair()
            } catch (e: Throwable) {
                nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                return@withLock Result.failure(e)
            }

            try {
                val csrPem = keyProvider.buildCsrPem(
                    alias = staging.alias,
                    commonName = state.deviceId.ifBlank { "pending" },
                )
                when (val result = enrollmentApi.renewCert(state.apiBaseUrl, currentClient, csrPem)) {
                    is ApiResult.Success -> {
                        val response = result.value
                        val oldAlias = state.activeKeyAlias
                        store.updateRotatedCert(staging.alias, response)
                        httpClientProvider.evictMtlsClient(oldAlias)
                        val newClient = httpClientProvider.mtlsClientFor(staging.alias, response.certPem)
                        wsClient.reconnectWith(UrlNormalizer.deriveWsUrl(state.apiBaseUrl), newClient)
                        if (oldAlias.isNotBlank() && oldAlias != staging.alias) {
                            safeDeleteKey(oldAlias)
                        }
                        nextRenewAllowedAtMs = if (
                            response.expiresAtMs > 0L &&
                            (response.expiresAtMs - now) <= RENEWAL_WINDOW_MS
                        ) {
                            now + RENEW_NO_PROGRESS_COOLDOWN_MS
                        } else {
                            0L
                        }
                        Result.success(Unit)
                    }

                    is ApiResult.Revoked -> {
                        safeDeleteKey(staging.alias)
                        handleRevocation()
                        Result.failure(DeviceRevokedException(result.message))
                    }

                    is ApiResult.Unauthorized -> {
                        safeDeleteKey(staging.alias)
                        nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                        Result.failure(IOException(result.message))
                    }

                    is ApiResult.Failure -> {
                        safeDeleteKey(staging.alias)
                        nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                        Result.failure(IOException(result.message))
                    }
                }
            } catch (e: CancellationException) {
                safeDeleteKey(staging.alias)
                throw e
            } catch (e: Throwable) {
                safeDeleteKey(staging.alias)
                nextRenewAllowedAtMs = now + RENEW_FAILURE_COOLDOWN_MS
                Result.failure(e)
            }
        }

    override suspend fun unenroll() {
        val currentAlias = store.state.value.activeKeyAlias
        clearActiveTurn()
        clearCaches()
        wsClient.stop()
        if (currentAlias.isNotBlank()) {
            httpClientProvider.evictMtlsClient(currentAlias)
            safeDeleteKey(currentAlias)
        }
        nextRenewAllowedAtMs = 0L
        store.clearEnrollment()
    }

    override suspend fun setPreferredLanguageTag(tag: String) {
        store.setPreferredLanguageTag(tag)
    }

    override suspend fun setRemoteControlEnabled(enabled: Boolean) {
        store.setRemoteControlEnabled(enabled)
    }

    override suspend fun setHapticsEnabled(enabled: Boolean) {
        store.setHapticsEnabled(enabled)
    }

    override suspend fun setAutoUpdateEnabled(enabled: Boolean) {
        store.setAutoUpdateEnabled(enabled)
    }

    private suspend fun <T> singleReplyRequest(
        request: Request,
        transform: (Reply) -> Result<T>,
    ): Result<T> = try {
        val reply = wsClient.sendRequest(request).firstOrNull()
            ?: return Result.failure(IOException("No reply received from server"))
        transform(reply)
    } catch (e: DeviceRevokedException) {
        handleRevocation()
        Result.failure(e)
    } catch (e: CancellationException) {
        throw e
    } catch (e: Throwable) {
        Result.failure(e)
    }

    private fun applyTurnReply(reply: Reply) {
        _activeTurn.update { current ->
            if (current == null) return@update null
            when (reply) {
                is Reply.Accepted -> current.copy(turnId = reply.id)

                is Reply.Progress -> current.copy(
                    turnId = reply.id,
                    progressStatus = reply.status,
                )

                is Reply.StatusNoteReply -> current.copy(
                    turnId = reply.id,
                    statusNotes = current.statusNotes + reply.note,
                )

                is Reply.Chunk -> current.copy(
                    turnId = reply.id,
                    streamedMarkdown = current.streamedMarkdown + reply.text,
                )

                // Appended even if there is one with this id: the server sends each widget once.
                is Reply.Widget -> current.copy(
                    turnId = reply.id,
                    widgets = current.widgets + reply.widget,
                )

                is Reply.Reset -> current.copy(
                    turnId = reply.id,
                    streamedMarkdown = "",
                    widgets = emptyList(),
                )

                is Reply.Question -> current.copy(
                    turnId = reply.id,
                    conversationId = reply.conversationId,
                    pendingQuestion = reply.question,
                )

                is Reply.QuestionCleared -> current.copy(
                    turnId = reply.id,
                    conversationId = reply.conversationId,
                    pendingQuestion = null,
                    clearedQuestion = current.pendingQuestion?.let { ClearedQuestion(it, reply.answer) }
                        ?: current.clearedQuestion,
                )

                is Reply.Answer -> current.copy(
                    turnId = reply.id,
                    conversationId = reply.conversationId ?: current.conversationId,
                    streamedMarkdown = reply.text,
                    widgets = reply.widgets.ifEmpty { current.widgets },
                    statusNotes = if (reply.statusNotes.isNotEmpty()) reply.statusNotes else current.statusNotes,
                    pendingQuestion = null,
                    isStreaming = false,
                    isCompleted = true,
                )

                is Reply.Failed -> current.copy(
                    turnId = reply.id,
                    isStreaming = false,
                    isCompleted = false,
                    failReason = reply.reason,
                    errorMessage = reply.message,
                )

                is Reply.Cancelled -> current.copy(
                    turnId = reply.id ?: current.turnId,
                    isStreaming = false,
                    failReason = FailReason.CANCELLED,
                )

                is Reply.InboxQueued -> current.copy(
                    waiting = current.waiting.filter { it.turnId != reply.message.turnId } + reply.message,
                )

                is Reply.InboxRemoved -> {
                    val (gone, waiting) = current.waiting.partition { it.turnId == reply.turnId }
                    current.copy(
                        waiting = waiting,
                        takenIn = if (reply.takenIn) current.takenIn + gone else current.takenIn,
                    )
                }

                // A refused request: no other reply follows.
                is Reply.Error -> current.copy(
                    isStreaming = false,
                    errorMessage = reply.message,
                )

                else -> current
            }
        }
    }

    private suspend fun handleRevocation() {
        _activeTurn.update { current ->
            current?.copy(isStreaming = false, isRevoked = true)
        }
        store.markRevoked()
        wsClient.stop()
    }

    private fun updateCachedHistoryFeed(feed: Reply.HistoryFeed, limit: Long) {
        _cachedHistoryFeed.update { existing ->
            // Narrow active-thread checks (e.g. limit = 1) must not truncate the cached list.
            if (existing == null || limit >= HISTORY_CACHE_MIN_LIMIT) {
                feed
            } else {
                existing.copy(
                    nowMs = feed.nowMs,
                    activeThreads = feed.activeThreads,
                )
            }
        }
    }

    private fun cacheConversation(conversationId: Long, fetched: LoadedTurns) {
        if (fetched.turns.isEmpty()) return
        synchronized(conversationCache) {
            val existing = conversationCache[conversationId]
            val fetchedLast = fetched.turns.last()
            val merged = if (
                existing != null &&
                fetched.turns.size < existing.turns.size &&
                existing.turns.lastOrNull()?.id == fetchedLast.id
            ) {
                existing.copy(turns = existing.turns.dropLast(1) + fetchedLast)
            } else {
                existing?.withNewest(fetched) ?: fetched
            }
            conversationCache[conversationId] = merged
        }
    }

    private fun clearCaches() {
        onForgetServer()
        _cachedHistoryFeed.value = null
        synchronized(conversationCache) {
            conversationCache.clear()
        }
    }

    private fun safeDeleteKey(alias: String) {
        try {
            keyProvider.deleteKey(alias)
        } catch (_: Throwable) {
            // Best-effort cleanup of staging/old keys.
        }
    }

    private companion object {
        const val RENEWAL_WINDOW_MS = 14L * 86_400_000L
        const val RENEW_FAILURE_COOLDOWN_MS = 5_000L
        const val RENEW_NO_PROGRESS_COOLDOWN_MS = 3_600_000L
        const val HISTORY_CACHE_MIN_LIMIT = 10L
        const val MAX_CACHED_CONVERSATIONS = 16
    }
}
