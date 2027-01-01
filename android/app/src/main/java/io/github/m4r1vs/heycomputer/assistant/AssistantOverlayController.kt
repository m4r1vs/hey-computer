package io.github.m4r1vs.heycomputer.assistant

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import io.github.m4r1vs.heycomputer.control.LocalAction
import io.github.m4r1vs.heycomputer.control.LocalPhraseRouter
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.ClearedQuestion
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.answerNow
import io.github.m4r1vs.heycomputer.data.isConnected
import io.github.m4r1vs.heycomputer.data.withCards
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.defaultSpeechLanguages
import io.github.m4r1vs.heycomputer.stt.parseConfiguredLanguages
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardMessage
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.contract

sealed interface OverlayUiState {
    data object NotEnrolled : OverlayUiState

    data object PermissionNeeded : OverlayUiState

    data class ModelDownloading(
        val languageTag: String,
        val progressPercent: Int? = null,
        val isScheduled: Boolean = false,
        val statusText: String = "Downloading speech model…",
    ) : OverlayUiState

    data class Listening(
        val partialText: String = "",
        val rmsDb: Float = 0f,
        val conversationId: Long? = null,
        val replyToTurnId: Long? = null,
        val isReady: Boolean = false,
        val activeLanguages: List<String> = emptyList(),
        val detectedLanguage: String? = null,
    ) : OverlayUiState

    data class Editing(
        val draftText: String = "",
        val conversationId: Long? = null,
        val replyToTurnId: Long? = null,
        val infoBanner: String? = null,
    ) : OverlayUiState

    data class Streaming(
        val promptText: String,
        val turnId: Long? = null,
        val conversationId: Long? = null,
        val progressStatus: String? = null,
        val statusNotes: List<StatusNote> = emptyList(),
        val streamedMarkdown: String = "",
        val widgets: List<WidgetSpec> = emptyList(),
        val pendingQuestion: PendingQuestion? = null,
        val isSubmittingAnswer: Boolean = false,
        /** The last answer to [pendingQuestion], if it did not get through. */
        val lostAnswer: LostAnswer? = null,
        val clearedQuestion: ClearedQuestion? = null,
        val isCancelling: Boolean = false,
        /** What was being written when a card started this turn. */
        val draft: String = "",
    ) : OverlayUiState {
        /** Not while there is a question: the server would take whatever is said for its answer. */
        val canBeNudged: Boolean get() = turnId != null && pendingQuestion == null && !isCancelling

        val canBeAnswered: Boolean get() = conversationId != null && pendingQuestion != null && !isCancelling
    }

    data class Completed(
        val turnId: Long,
        val conversationId: Long?,
        val promptText: String,
        val answerMarkdown: String,
        val widgets: List<WidgetSpec> = emptyList(),
        val statusNotes: List<StatusNote> = emptyList(),
        val title: String? = null,
        val isLoadingDetails: Boolean = false,
        val errorDetail: String? = null,
    ) : OverlayUiState

    data class LocalActionConfirmed(
        val promptText: String,
        val headline: String,
        val detail: String? = null,
        val isError: Boolean = false,
        val autoDismissMs: Long = AUTO_DISMISS_MS,
    ) : OverlayUiState {
        companion object {
            const val AUTO_DISMISS_MS: Long = 1_500L
        }
    }

    data class Error(
        val title: String,
        val detail: String,
        val isRevoked: Boolean = false,
        val retryPrompt: String? = null,
        /**
         * The turn with the card whose control has started this one. Its words belong to the daemon, and without the
         * ticks they are another request: the way to try again is the card.
         */
        val cardTurnId: Long? = null,
        val replyToTurnId: Long? = null,
        val conversationId: Long? = null,
    ) : OverlayUiState
}

/** Each one is another: the same answer can fail twice for the same reason. */
class LostAnswer(val text: String, val problem: String)

/** Whether what is being written since [before] is still meant for the same conversation. */
internal fun OverlayUiState.goesOnFrom(before: OverlayUiState?): Boolean {
    val (turn, conversation) = before?.thread ?: return false
    val (turnNow, conversationNow) = thread ?: return false
    // A new conversation has no number yet.
    val isJustAccepted = before is OverlayUiState.Streaming && this is OverlayUiState.Streaming && turn == null
    return isJustAccepted || turn != null && turn == turnNow || conversation != null && conversation == conversationNow
}

private val OverlayUiState.thread: Pair<Long?, Long?>?
    get() = when (this) {
        is OverlayUiState.Streaming -> turnId to conversationId
        is OverlayUiState.Completed -> turnId to conversationId
        else -> null
    }

/**
 * The turn whose cards a message from here can tell about. While one is said or written that replies to it, [kept] has
 * the turn, as its answer is not shown any more.
 */
internal fun OverlayUiState.answerWithCards(kept: Pair<Long, List<WidgetSpec>>?): Pair<Long, List<WidgetSpec>>? =
    when (this) {
        is OverlayUiState.Completed -> turnId to widgets
        // The answer to its question is no message.
        is OverlayUiState.Streaming -> turnId?.takeIf { pendingQuestion == null }?.let { it to widgets }
        is OverlayUiState.Listening -> kept?.takeIf { it.first == replyToTurnId }
        is OverlayUiState.Editing -> kept?.takeIf { it.first == replyToTurnId }
        is OverlayUiState.Error -> kept?.takeIf { it.first == replyToTurnId }
        OverlayUiState.NotEnrolled,
        OverlayUiState.PermissionNeeded,
        is OverlayUiState.ModelDownloading,
        is OverlayUiState.LocalActionConfirmed,
        -> null
    }

/** Whether a message from here would run into a turn that a card is starting. */
internal val OverlayUiState.repliesToATurn: Boolean
    get() = when (this) {
        is OverlayUiState.Completed -> true
        is OverlayUiState.Listening -> replyToTurnId != null
        is OverlayUiState.Editing -> replyToTurnId != null
        is OverlayUiState.Error -> replyToTurnId != null
        // There is a turn already, and it can be nudged.
        is OverlayUiState.Streaming,
        OverlayUiState.NotEnrolled,
        OverlayUiState.PermissionNeeded,
        is OverlayUiState.ModelDownloading,
        is OverlayUiState.LocalActionConfirmed,
        -> false
    }

/** What is being said or written there. */
private val OverlayUiState.draft: String
    get() = when (this) {
        is OverlayUiState.Listening -> partialText
        is OverlayUiState.Editing -> draftText
        is OverlayUiState.Streaming -> draft
        else -> ""
    }

@OptIn(ExperimentalContracts::class)
private fun OverlayUiState.asks(question: PendingQuestion, conversationId: Long): Boolean {
    contract { returns(true) implies (this@asks is OverlayUiState.Streaming) }
    return this is OverlayUiState.Streaming &&
        this.conversationId == conversationId &&
        pendingQuestion == question
}

class AssistantOverlayController(
    private val scope: CoroutineScope,
    private val backend: HeyComputerBackend,
    private val speechController: SpeechController,
    private val hasRecordAudioPermission: () -> Boolean,
    private val localPhraseRouter: LocalPhraseRouter = LocalPhraseRouter(),
    private val executeLocalAction: (LocalAction) -> Result<String> = {
        Result.failure(UnsupportedOperationException("No local executor"))
    },
    private val haptics: HapticsPlayer = NoOpHapticsPlayer,
    private val cardInputs: CardInputs = CardInputs(),
    /** Whether a card was told to start a turn, and the daemon has not answered yet. */
    private val isCardStarting: () -> Boolean = { false },
) {
    private val _uiState = MutableStateFlow<OverlayUiState>(OverlayUiState.NotEnrolled)
    val uiState: StateFlow<OverlayUiState> = _uiState.asStateFlow()

    private val _sessionEpoch = MutableStateFlow(0L)
    val sessionEpoch: StateFlow<Long> = _sessionEpoch.asStateFlow()

    private val _isViewingActiveTurn = MutableStateFlow(false)
    val isViewingActiveTurn: StateFlow<Boolean> = _isViewingActiveTurn.asStateFlow()

    val connectionState: StateFlow<WsConnectionState> get() = backend.connectionState

    private val _autoDismissEvents = MutableSharedFlow<Unit>(extraBufferCapacity = 4)
    val autoDismissEvents: SharedFlow<Unit> = _autoDismissEvents.asSharedFlow()

    private val _pickerConversations = MutableStateFlow(
        backend.cachedHistoryFeed.value?.let { buildPickerConversations(it) }.orEmpty(),
    )
    val pickerConversations: StateFlow<List<PickerConversation>> = _pickerConversations.asStateFlow()

    private val _isPickerLoading = MutableStateFlow(false)
    val isPickerLoading: StateFlow<Boolean> = _isPickerLoading.asStateFlow()

    private var listeningEpoch: Long = 0L
    private var isListeningActive: Boolean = false
    private var downloadEpoch: Long = 0L
    private var supportCheckJob: Job? = null
    private var autoDismissJob: Job? = null
    private var feedRefreshJob: Job? = null
    private var hoverPrefetchJob: Job? = null
    private var loadPickedConversationJob: Job? = null
    private var lastHoveredConversationId: Long? = null
    private var attachedForOverlayView: Boolean = false
    private var followActiveTurn: Boolean = false
    private var preparedForCurrentShow: Boolean = false
    private var pendingConversationId: Long? = null
    private var pendingReplyToTurnId: Long? = null

    /** Read while the input bar is drawn. */
    private var keptCards by mutableStateOf<Pair<Long, List<WidgetSpec>>?>(null)
    private var lastDownloadLanguageTag: String? = null
    private var isSessionVisible: Boolean = false
    val isVisible: Boolean get() = isSessionVisible
    private var overlayOpenHapticJob: Job? = null
    private var lastReceivedHapticTurnId: Long = -1L
    private var lastSeenTurnId: Long = -1L
    private var lastQuestionHapticKey: Pair<Long?, Long>? = null
    private var lastErrorHapticKey: String? = null

    /** The start of the turn whose prompt was given back after it was cancelled. */
    private var givenBackTurn: Long? = null

    init {
        scope.launch {
            backend.enrollmentState.collect { enrollment ->
                if (enrollment.revoked) {
                    cancelSpeechAndDownload()
                    setFollowingActiveTurn(false)
                    _uiState.value = revokedErrorState()
                }
            }
        }

        scope.launch {
            backend.activeTurn.collect { snapshot ->
                if (snapshot == null) return@collect
                if (!followActiveTurn) {
                    if (!isCardTurnForCurrentReply(snapshot)) return@collect
                    setFollowingActiveTurn(true)
                }
                applyActiveTurnSnapshot(snapshot)
            }
        }

        scope.launch {
            backend.changedCards.collect { changed ->
                keptCards = keptCards?.let { (turnId, widgets) -> turnId to widgets.withCards(turnId, changed) }
                _uiState.update { state ->
                    when (state) {
                        // The active turn, which has them already, is what a running one shows.
                        is OverlayUiState.Completed ->
                            state.copy(widgets = state.widgets.withCards(state.turnId, changed))
                        else -> state
                    }
                }
            }
        }

        scope.launch {
            backend.cachedHistoryFeed.collect { feed ->
                val items = feed?.let { buildPickerConversations(it) }.orEmpty()
                _pickerConversations.value = items
                if (items.isNotEmpty()) {
                    _isPickerLoading.value = false
                }
            }
        }
    }

    fun prepareForShow(
        showActiveTurn: Boolean = false,
        showCompletedTurn: Boolean = false,
    ) {
        givenBackTurn = null
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        cancelPickerJobs()
        overlayOpenHapticJob?.cancel()
        overlayOpenHapticJob = null
        preparedForCurrentShow = true
        _sessionEpoch.value += 1L
        pendingConversationId = null
        pendingReplyToTurnId = null

        val enrollment = backend.enrollmentState.value
        if (!enrollment.isEnrolled) {
            setFollowingActiveTurn(false)
            _uiState.value = if (enrollment.revoked) {
                revokedErrorState()
            } else {
                OverlayUiState.NotEnrolled
            }
            return
        }

        val active = backend.activeTurn.value
        val shouldShowActive = active != null && (
            (showActiveTurn && active.isLive) ||
                (showCompletedTurn && (active.isCompleted || active.errorMessage != null))
            )
        if (shouldShowActive) {
            setFollowingActiveTurn(true)
            pendingConversationId = active.conversationId
            applyActiveTurnSnapshot(active)
            return
        }

        if (!hasRecordAudioPermission()) {
            setFollowingActiveTurn(false)
            _uiState.value = OverlayUiState.PermissionNeeded
            return
        }

        setFollowingActiveTurn(false)
        _uiState.value = defaultListeningState(enrollment.preferredLanguageTag)
    }

    fun onSessionShown(
        showActiveTurn: Boolean = false,
        showCompletedTurn: Boolean = false,
    ) {
        if (!preparedForCurrentShow) {
            prepareForShow(
                showActiveTurn = showActiveTurn,
                showCompletedTurn = showCompletedTurn,
            )
        }
        preparedForCurrentShow = false
        isSessionVisible = true
        updateViewingActiveTurn()
        overlayOpenHapticJob?.cancel()
        overlayOpenHapticJob = scope.launch {
            delay(OVERLAY_OPEN_HAPTIC_DELAY_MS)
            haptics.play(HapticCue.OVERLAY_OPEN)
        }

        val enrollment = backend.enrollmentState.value
        if (!enrollment.isEnrolled) return

        onPrefetchConversations()

        if (followActiveTurn) {
            return
        }

        if (!hasRecordAudioPermission()) return

        startVoiceFlow(conversationId = null, replyToTurnId = null)
    }

    fun onSessionHidden() {
        isSessionVisible = false
        overlayOpenHapticJob?.cancel()
        overlayOpenHapticJob = null
        preparedForCurrentShow = false
        cancelPickerJobs(includeFeedRefresh = true)
        // Release the mic and invalidate late callbacks, but keep any server stream running.
        cancelSpeechAndDownload()
        cancelAutoDismiss()

        // Viewing a running thread from the picker must not hijack the next power-button hold.
        if (attachedForOverlayView) {
            attachedForOverlayView = false
            backend.clearActiveTurn()
        }

        // Always detach from activeTurn and reset UI state even when a turn is live in the
        // background so reopening the reused window never flashes the previous thread.
        setFollowingActiveTurn(false)
        givenBackTurn = null
        keptCards = null
        pendingConversationId = null
        pendingReplyToTurnId = null
        val enrollment = backend.enrollmentState.value
        _uiState.value = when {
            !enrollment.isEnrolled -> if (enrollment.revoked) revokedErrorState() else OverlayUiState.NotEnrolled
            !hasRecordAudioPermission() -> OverlayUiState.PermissionNeeded
            else -> defaultListeningState(enrollment.preferredLanguageTag)
        }
    }

    private fun updateViewingActiveTurn() {
        _isViewingActiveTurn.value = isSessionVisible && followActiveTurn
    }

    private fun setFollowingActiveTurn(following: Boolean) {
        followActiveTurn = following
        updateViewingActiveTurn()
    }

    private fun isCardTurnForCurrentReply(snapshot: ActiveTurnSnapshot): Boolean =
        isSessionVisible &&
            snapshot.isLive &&
            snapshot.startedBy != null &&
            pendingReplyToTurnId != null &&
            snapshot.startedBy.turnId == pendingReplyToTurnId

    private fun defaultListeningState(preferredLanguageTag: String): OverlayUiState.Listening =
        OverlayUiState.Listening(
            activeLanguages = parseConfiguredLanguages(preferredLanguageTag.ifBlank { null }),
        )

    fun onPrefetchConversations() {
        if (!backend.enrollmentState.value.isEnrolled) return
        if (feedRefreshJob?.isActive == true) return
        _isPickerLoading.value = _pickerConversations.value.isEmpty()
        feedRefreshJob = scope.launch {
            try {
                backend.fetchHistoryFeed(limit = PICKER_FEED_LIMIT)
                    .onSuccess { feed ->
                        if (backend.cachedHistoryFeed.value == null) {
                            _pickerConversations.value = buildPickerConversations(feed)
                        }
                    }
            } finally {
                _isPickerLoading.value = false
            }
        }
    }

    fun onPickerEngaged() {
        lastHoveredConversationId = null
        hoverPrefetchJob?.cancel()
        hoverPrefetchJob = null
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        haptics.play(HapticCue.PICKER_OPEN)
        onPrefetchConversations()
    }

    fun onPickerHover(conversationId: Long?) {
        if (conversationId == lastHoveredConversationId) return
        lastHoveredConversationId = conversationId
        hoverPrefetchJob?.cancel()
        hoverPrefetchJob = null
        if (conversationId != null) {
            haptics.play(HapticCue.PICKER_TICK)
            if (
                backend.enrollmentState.value.isEnrolled &&
                backend.cachedConversation(conversationId) == null
            ) {
                hoverPrefetchJob = scope.launch {
                    delay(HOVER_PREFETCH_DELAY_MS)
                    backend.fetchConversation(conversationId, limit = 1)
                }
            }
        }
    }

    fun onPickerHoverSearchConversations() {
        if (lastHoveredConversationId == SEARCH_CONVERSATIONS_HOVER_ID) return
        lastHoveredConversationId = SEARCH_CONVERSATIONS_HOVER_ID
        hoverPrefetchJob?.cancel()
        hoverPrefetchJob = null
        haptics.play(HapticCue.PICKER_TICK)
    }

    fun onPickerCancelled() {
        lastHoveredConversationId = null
        hoverPrefetchJob?.cancel()
        hoverPrefetchJob = null
        if (
            backend.enrollmentState.value.isEnrolled &&
            hasRecordAudioPermission() &&
            _uiState.value is OverlayUiState.Listening
        ) {
            startVoiceFlow(conversationId = null, replyToTurnId = null)
        }
    }

    fun onSelectPickedConversation(item: PickerConversation) {
        cancelPickerJobs()
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        haptics.play(HapticCue.PICKER_SELECT)

        pendingConversationId = item.conversationId
        pendingReplyToTurnId = item.latestTurnId

        if (item.isActive && item.status != TurnStatus.QUEUED) {
            setFollowingActiveTurn(true)
            attachedForOverlayView = true
            lastReceivedHapticTurnId = -1L
            lastQuestionHapticKey = null
            lastErrorHapticKey = null
            _uiState.value = OverlayUiState.Streaming(
                promptText = item.requestPreview.ifBlank { item.title },
                turnId = item.latestTurnId,
                conversationId = item.conversationId,
                progressStatus = item.subtitle.ifBlank { null },
            )
            backend.attachToConversation(item.conversationId)
            return
        }

        if (item.isActive && item.status == TurnStatus.QUEUED) {
            setFollowingActiveTurn(false)
            attachedForOverlayView = false
            val initialPrompt = item.requestPreview.ifBlank { item.title }
            _uiState.value = OverlayUiState.Completed(
                turnId = item.latestTurnId,
                conversationId = item.conversationId,
                promptText = initialPrompt,
                answerMarkdown = "",
                title = item.title,
                isLoadingDetails = true,
            )
            loadPickedConversationJob = scope.launch {
                val result = backend.fetchTurn(item.latestTurnId)
                if (!isActive) return@launch
                result.fold(
                    onSuccess = { turn ->
                        // It can have started, or even ended, since the list was loaded.
                        val answer = turn?.answer.orEmpty()
                        val isUnfinished = when (turn?.status ?: item.status) {
                            TurnStatus.QUEUED, TurnStatus.RUNNING, TurnStatus.NEEDS_ATTENTION -> true
                            TurnStatus.COMPLETED, TurnStatus.SUPPRESSED, TurnStatus.FAILED, TurnStatus.CANCELLED -> false
                        }
                        _uiState.update { state ->
                            if (state is OverlayUiState.Completed && state.turnId == item.latestTurnId) {
                                state.copy(
                                    promptText = turn?.request?.ifBlank { null } ?: initialPrompt,
                                    answerMarkdown = if (isUnfinished) answer.ifBlank { QUEUED_PLACEHOLDER_ANSWER } else answer,
                                    widgets = turn?.widgets.orEmpty(),
                                    statusNotes = turn?.statusNotes.orEmpty(),
                                    isLoadingDetails = false,
                                    errorDetail = turn?.errorMessage?.takeIf { it.isNotBlank() },
                                )
                            } else {
                                state
                            }
                        }
                    },
                    onFailure = { error ->
                        _uiState.update { state ->
                            if (state is OverlayUiState.Completed && state.turnId == item.latestTurnId) {
                                state.copy(
                                    answerMarkdown = QUEUED_PLACEHOLDER_ANSWER,
                                    isLoadingDetails = false,
                                    errorDetail = error.message?.takeIf { it.isNotBlank() },
                                )
                            } else {
                                state
                            }
                        }
                    },
                )
            }
            return
        }

        setFollowingActiveTurn(false)
        attachedForOverlayView = false
        val cachedTurn = backend.cachedConversation(item.conversationId)?.turns?.lastOrNull()
        if (cachedTurn != null) {
            pendingReplyToTurnId = cachedTurn.id
            _uiState.value = OverlayUiState.Completed(
                turnId = cachedTurn.id,
                conversationId = item.conversationId,
                promptText = cachedTurn.request.ifBlank { item.title },
                answerMarkdown = cachedTurn.answer,
                widgets = cachedTurn.widgets,
                statusNotes = cachedTurn.statusNotes,
                title = item.title,
                isLoadingDetails = false,
                errorDetail = cachedTurn.errorMessage?.takeIf { it.isNotBlank() } ?: item.errorPreview,
            )
            if (cachedTurn.id == item.latestTurnId) {
                return
            }
            loadPickedConversationJob = launchLoadLatestPickedTurn(item)
            return
        }

        _uiState.value = OverlayUiState.Completed(
            turnId = item.latestTurnId,
            conversationId = item.conversationId,
            promptText = item.requestPreview.ifBlank { item.title },
            answerMarkdown = item.answerPreview,
            title = item.title,
            isLoadingDetails = true,
            errorDetail = item.errorPreview,
        )
        loadPickedConversationJob = launchLoadLatestPickedTurn(item)
    }

    fun onQuickOpenConversations() {
        cancelPickerJobs()
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        haptics.play(HapticCue.PICKER_SELECT)
    }

    /** The orb was pushed back into the edge: what was said until now is not a request. The overlay hides next. */
    fun onPushedBack() = cancelSpeechAndDownload()

    fun onTapToEdit() {
        val current = _uiState.value as? OverlayUiState.Listening ?: return
        cancelPickerJobs()
        invalidateListening()
        cancelAutoDismiss()
        setFollowingActiveTurn(false)
        _uiState.value = OverlayUiState.Editing(
            draftText = current.partialText,
            conversationId = current.conversationId,
            replyToTurnId = current.replyToTurnId,
        )
        haptics.play(HapticCue.SWITCH_TO_TYPING)
    }

    fun onStopListening() {
        if (_uiState.value is OverlayUiState.Listening) {
            speechController.stopListening()
        }
    }

    fun onDraftChanged(text: String) {
        _uiState.update { state ->
            if (state is OverlayUiState.Editing) state.copy(draftText = text) else state
        }
    }

    /** The turn whose cards the input bar can tell about in [state], which is the current one. */
    fun answerWithCards(state: OverlayUiState): Pair<Long, List<WidgetSpec>>? = state.answerWithCards(keptCards)

    private fun cardChanges(): CardChanges = CardChanges(cardInputs, listOfNotNull(answerWithCards(_uiState.value)))

    /** Before the answer on the screen makes room for a message that replies to it. */
    private fun keepCards() {
        val state = _uiState.value
        if (state is OverlayUiState.Completed || state is OverlayUiState.Streaming) {
            keptCards = answerWithCards(state) ?: return
        }
    }

    /** Computer drops what it does right now, and goes on in the same conversation with [message] in mind. */
    private fun nudge(running: OverlayUiState.Streaming, message: () -> CardMessage) {
        val turnId = running.turnId ?: return
        if (!running.canBeNudged || !backend.isConnected) return
        val sent = message()
        // It is a turn of this phone from here on, also if it was only looked at.
        attachedForOverlayView = false
        cancelPickerJobs()
        setFollowingActiveTurn(true)
        pendingReplyToTurnId = turnId
        pendingConversationId = running.conversationId
        lastReceivedHapticTurnId = -1L
        lastErrorHapticKey = null
        _uiState.value = OverlayUiState.Streaming(promptText = sent.text, conversationId = running.conversationId)
        haptics.play(HapticCue.MESSAGE_SENT)
        backend.startAsk(
            text = sent.text,
            source = InputSource.TYPED,
            replyToTurnId = turnId,
            isNudge = true,
            onSettled = sent::settle,
        )
    }

    /** From the input bar, which shows the changes on a card that go along. */
    fun onSubmitTyped(text: String) = submit(text) { cardChanges().messageOf(it) }

    /** What a card asks Computer when it is pressed. It says all by itself. */
    fun onCardPrompt(text: String) = submit(text) { CardMessage(it) }

    private fun submit(text: String, messageOf: (String) -> CardMessage) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return

        val current = _uiState.value
        keepCards()
        if (current is OverlayUiState.Streaming) return nudge(current) { messageOf(trimmed) }
        if (current.repliesToATurn && isCardStarting()) return
        val replyToTurnId = when (current) {
            is OverlayUiState.Completed -> current.turnId
            is OverlayUiState.Editing -> current.replyToTurnId
            is OverlayUiState.Listening -> current.replyToTurnId
            else -> pendingReplyToTurnId
        }
        val conversationId = when (current) {
            is OverlayUiState.Completed -> current.conversationId
            is OverlayUiState.Editing -> current.conversationId
            is OverlayUiState.Listening -> current.conversationId
            else -> pendingConversationId
        }

        attachedForOverlayView = false
        cancelPickerJobs()
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        if (answers(trimmed, replyToTurnId)) return
        if (replyToTurnId == null && tryHandleLocalAction(trimmed)) {
            return
        }
        val message = messageOf(trimmed)
        setFollowingActiveTurn(true)
        pendingReplyToTurnId = replyToTurnId
        pendingConversationId = conversationId
        lastReceivedHapticTurnId = -1L
        lastErrorHapticKey = null
        _uiState.value = OverlayUiState.Streaming(
            promptText = message.text,
            conversationId = conversationId,
        )
        haptics.play(HapticCue.MESSAGE_SENT)
        backend.startAsk(
            text = message.text,
            source = InputSource.TYPED,
            replyToTurnId = replyToTurnId,
            forceNew = replyToTurnId == null,
            onSettled = message::settle,
        )
    }

    /** A card of the answer on the screen asks the daemon for something that starts a turn, which comes as the active one. */
    fun onCardStartsTurn() {
        val shown = _uiState.value as? OverlayUiState.Completed ?: return
        // It is a turn of this phone from here on, also if the answer was only looked at.
        attachedForOverlayView = false
        cancelAutoDismiss()
        setFollowingActiveTurn(true)
        pendingReplyToTurnId = shown.turnId
        pendingConversationId = shown.conversationId
        lastReceivedHapticTurnId = -1L
        lastErrorHapticKey = null
        haptics.play(HapticCue.MESSAGE_SENT)
    }

    fun onSendLocalPromptToAssistant() {
        val promptText = (_uiState.value as? OverlayUiState.LocalActionConfirmed)?.promptText ?: return
        attachedForOverlayView = false
        cancelPickerJobs()
        cancelAutoDismiss()
        setFollowingActiveTurn(true)
        pendingConversationId = null
        pendingReplyToTurnId = null
        lastReceivedHapticTurnId = -1L
        lastErrorHapticKey = null
        _uiState.value = OverlayUiState.Streaming(
            promptText = promptText,
            conversationId = null,
        )
        haptics.play(HapticCue.MESSAGE_SENT)
        backend.startAsk(
            text = promptText,
            source = InputSource.VOICE,
            replyToTurnId = null,
            forceNew = true,
        )
    }

    fun cancelAutoDismiss() {
        autoDismissJob?.cancel()
        autoDismissJob = null
    }

    /**
     * Hides the assistant bottom sheet when autonomous phone control takes over
     * the display (or opens a URL/app) so the sheet does not obscure the target
     * app or intercept accessibility focus. Keeps the sheet open when waiting
     * for a runtime user question.
     */
    fun dismissForPhoneControl() {
        if (!isSessionVisible) return
        val current = _uiState.value
        if (current is OverlayUiState.Streaming && current.pendingQuestion != null) return
        cancelAutoDismiss()
        _autoDismissEvents.tryEmit(Unit)
    }

    fun onStartFollowUpVoice(turnId: Long, conversationId: Long?) {
        attachedForOverlayView = false
        cancelPickerJobs()
        if (!backend.enrollmentState.value.isEnrolled) {
            onSessionShown()
            return
        }
        startVoiceFlow(conversationId = conversationId, replyToTurnId = turnId)
    }

    fun onStartNewVoice() {
        attachedForOverlayView = false
        cancelPickerJobs()
        if (!backend.enrollmentState.value.isEnrolled) {
            onSessionShown()
            return
        }
        startVoiceFlow(conversationId = null, replyToTurnId = null)
    }

    fun onSwitchToTyping() {
        val current = _uiState.value
        val wasEditing = current is OverlayUiState.Editing
        val draftText = when (current) {
            is OverlayUiState.Listening -> current.partialText
            is OverlayUiState.Error -> current.retryPrompt.orEmpty()
            else -> ""
        }
        val conversationId = when (current) {
            is OverlayUiState.Listening -> current.conversationId
            is OverlayUiState.Error -> current.conversationId
            else -> pendingConversationId
        }
        val replyToTurnId = when (current) {
            is OverlayUiState.Listening -> current.replyToTurnId
            is OverlayUiState.Error -> current.replyToTurnId
            else -> pendingReplyToTurnId
        }
        cancelPickerJobs()
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        setFollowingActiveTurn(false)
        pendingConversationId = conversationId
        pendingReplyToTurnId = replyToTurnId
        _uiState.value = OverlayUiState.Editing(
            draftText = draftText,
            conversationId = conversationId,
            replyToTurnId = replyToTurnId,
        )
        if (!wasEditing) {
            haptics.play(HapticCue.SWITCH_TO_TYPING)
        }
    }

    fun onStartVoiceFromEditing() {
        val current = _uiState.value as? OverlayUiState.Editing
        startVoiceFlow(
            conversationId = current?.conversationId ?: pendingConversationId,
            replyToTurnId = current?.replyToTurnId ?: pendingReplyToTurnId,
        )
    }

    fun onRetry() {
        val current = _uiState.value as? OverlayUiState.Error ?: return
        if (current.isRevoked) return
        attachedForOverlayView = false
        cancelPickerJobs()

        if (current.cardTurnId != null) {
            openCard(current.cardTurnId, current.conversationId)
            return
        }
        val prompt = current.retryPrompt?.trim()
        if (!prompt.isNullOrEmpty()) {
            if (current.repliesToATurn && isCardStarting()) return
            // The changes stand in it already.
            val message = cardChanges().messageOfOnly(prompt)
            setFollowingActiveTurn(true)
            pendingConversationId = current.conversationId
            pendingReplyToTurnId = current.replyToTurnId
            lastReceivedHapticTurnId = -1L
            lastErrorHapticKey = null
            _uiState.value = OverlayUiState.Streaming(
                promptText = prompt,
                conversationId = current.conversationId,
            )
            haptics.play(HapticCue.MESSAGE_SENT)
            backend.startAsk(
                text = prompt,
                source = InputSource.TYPED,
                replyToTurnId = current.replyToTurnId,
                forceNew = current.replyToTurnId == null,
                onSettled = message::settle,
            )
        } else {
            startVoiceFlow(
                conversationId = current.conversationId,
                replyToTurnId = current.replyToTurnId,
            )
        }
    }

    /** Shows the answer with a card again, as the daemon has it now. */
    private fun openCard(turnId: Long, conversationId: Long?) {
        setFollowingActiveTurn(false)
        pendingConversationId = conversationId
        pendingReplyToTurnId = turnId
        val loading = OverlayUiState.Completed(
            turnId = turnId,
            conversationId = conversationId,
            promptText = "",
            answerMarkdown = "",
            isLoadingDetails = true,
        )
        _uiState.value = loading
        loadPickedConversationJob = scope.launch {
            val result = backend.fetchTurn(turnId)
            _uiState.update { state ->
                if (state != loading) return@update state
                val turn = result.getOrNull()
                    ?: return@update loading.copy(
                        isLoadingDetails = false,
                        errorDetail = result.exceptionOrNull()?.message ?: "The answer is not there any more.",
                    )
                loading.copy(
                    promptText = turn.request.takeIf { turn.startedByAction == null }.orEmpty(),
                    answerMarkdown = turn.answer,
                    widgets = turn.widgets,
                    statusNotes = turn.statusNotes,
                    isLoadingDetails = false,
                )
            }
        }
    }

    fun onDownloadModelRetry() {
        val tag = lastDownloadLanguageTag
            ?: (_uiState.value as? OverlayUiState.ModelDownloading)?.languageTag
            ?: backend.enrollmentState.value.preferredLanguageTag.ifBlank { null }
            ?: defaultLanguageTag()
        startModelDownload(
            languageTag = tag,
            conversationId = pendingConversationId,
            replyToTurnId = pendingReplyToTurnId,
        )
    }

    fun onAnswerQuestion(answer: String) {
        val current = _uiState.value as? OverlayUiState.Streaming ?: return
        val conversationId = current.conversationId ?: return
        val question = current.pendingQuestion ?: return
        val trimmed = answer.trim()
        if (trimmed.isEmpty() || current.isSubmittingAnswer) return

        _uiState.update { state ->
            if (state is OverlayUiState.Streaming) {
                state.copy(isSubmittingAnswer = true, lostAnswer = null)
            } else {
                state
            }
        }
        scope.launch {
            val result = backend.answerNow(conversationId, trimmed)
            result.fold(
                onSuccess = {
                    _uiState.update { state ->
                        // Computer can already have asked the next one.
                        if (state.asks(question, conversationId)) {
                            state.copy(
                                isSubmittingAnswer = false,
                                pendingQuestion = null,
                            )
                        } else {
                            state
                        }
                    }
                },
                onFailure = { error ->
                    _uiState.update { state ->
                        if (state.asks(question, conversationId)) {
                            state.copy(
                                isSubmittingAnswer = false,
                                lostAnswer = LostAnswer(trimmed, error.message ?: SharedCopy.shared.composer.answerNotSent),
                            )
                        } else {
                            state
                        }
                    }
                },
            )
        }
    }

    /** What is said or written in reply to a turn that asks is its answer, and the card comes back to show it. */
    private fun answers(text: String, turnId: Long?): Boolean {
        val asking = backend.activeTurn.value
            ?.takeIf { turnId != null && it.turnId == turnId && it.isLive && it.pendingQuestion != null } ?: return false
        applyActiveTurnSnapshot(asking)
        onAnswerQuestion(text)
        return true
    }

    fun onCancelTurn() {
        val current = _uiState.value as? OverlayUiState.Streaming ?: return
        val turnId = current.turnId ?: return
        if (current.isCancelling) return

        _uiState.update { state ->
            if (state is OverlayUiState.Streaming) {
                state.copy(isCancelling = true)
            } else {
                state
            }
        }
        scope.launch {
            val result = backend.cancelTurn(turnId)
            result.onFailure { error ->
                _uiState.update { state ->
                    if (state is OverlayUiState.Streaming) {
                        state.copy(
                            isCancelling = false,
                            progressStatus = error.message ?: SharedCopy.shared.composer.notStopped,
                        )
                    } else {
                        state
                    }
                }
            }
        }
    }

    private fun startVoiceFlow(conversationId: Long?, replyToTurnId: Long?) {
        keepCards()
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        pendingConversationId = conversationId
        pendingReplyToTurnId = replyToTurnId
        setFollowingActiveTurn(false)

        if (!hasRecordAudioPermission()) {
            _uiState.value = OverlayUiState.PermissionNeeded
            return
        }

        val preferredTag = backend.enrollmentState.value.preferredLanguageTag.ifBlank { null }
        supportCheckJob = scope.launch {
            val support = try {
                speechController.checkSupport(preferredTag)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                _uiState.value = OverlayUiState.Editing(
                    draftText = "",
                    conversationId = conversationId,
                    replyToTurnId = replyToTurnId,
                    infoBanner = e.message ?: "On-device speech unavailable — type your prompt",
                )
                return@launch
            }
            if (!isActive) return@launch

            when {
                !support.available -> {
                    _uiState.value = OverlayUiState.Editing(
                        draftText = "",
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                        infoBanner = support.errorMessage
                            ?: "On-device speech unavailable — type your prompt",
                    )
                }

                support.needsDownload && support.resolvedLanguageTag != null -> {
                    startModelDownload(
                        languageTag = support.resolvedLanguageTag,
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                    )
                }

                support.canCheckSupport && support.resolvedLanguageTag == null -> {
                    _uiState.value = OverlayUiState.Editing(
                        draftText = "",
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                        infoBanner = support.errorMessage
                            ?: "Speech language unavailable on-device — type your prompt",
                    )
                }

                else -> {
                    val languageTag = support.resolvedLanguageTag
                        ?: defaultLanguageTag()
                    val switchLanguages = support.readyLanguages.ifEmpty { listOf(languageTag) }
                    beginListening(
                        languageTag = languageTag,
                        switchLanguages = switchLanguages,
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                    )
                }
            }
        }
    }

    private fun startModelDownload(
        languageTag: String,
        conversationId: Long?,
        replyToTurnId: Long?,
    ) {
        val epoch = ++downloadEpoch
        lastDownloadLanguageTag = languageTag
        _uiState.value = OverlayUiState.ModelDownloading(languageTag = languageTag)

        speechController.downloadModel(languageTag) { event ->
            if (epoch != downloadEpoch) return@downloadModel
            if (_uiState.value !is OverlayUiState.ModelDownloading) return@downloadModel

            when (event) {
                is SpeechEvent.ModelDownloading -> {
                    val statusText = when {
                        event.isScheduled -> "Speech model download scheduled…"
                        event.progressPercent != null -> "Downloading speech model (${event.progressPercent}%)…"
                        else -> "Downloading speech model…"
                    }
                    _uiState.value = OverlayUiState.ModelDownloading(
                        languageTag = event.languageTag,
                        progressPercent = event.progressPercent,
                        isScheduled = event.isScheduled,
                        statusText = statusText,
                    )
                }

                is SpeechEvent.ModelDownloadComplete -> {
                    downloadEpoch++
                    beginListening(
                        languageTag = event.languageTag,
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                    )
                }

                is SpeechEvent.ModelDownloadFailed -> {
                    downloadEpoch++
                    _uiState.value = OverlayUiState.Editing(
                        draftText = "",
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                        infoBanner = event.message,
                    )
                }

                is SpeechEvent.Unavailable -> {
                    downloadEpoch++
                    _uiState.value = OverlayUiState.Editing(
                        draftText = "",
                        conversationId = conversationId,
                        replyToTurnId = replyToTurnId,
                        infoBanner = event.reason,
                    )
                }

                else -> Unit
            }
        }
    }

    private fun beginListening(
        languageTag: String,
        switchLanguages: List<String> = emptyList(),
        conversationId: Long?,
        replyToTurnId: Long?,
    ) {
        val activeLanguages =
            (listOf(languageTag) + switchLanguages)
                .filter { it.isNotBlank() }
                .distinctBy { it.lowercase(Locale.ROOT) }
        val epoch = ++listeningEpoch
        isListeningActive = true
        _uiState.value = OverlayUiState.Listening(
            conversationId = conversationId,
            replyToTurnId = replyToTurnId,
            activeLanguages = activeLanguages,
        )

        speechController.startListening(languageTag, switchLanguages) { event ->
            if (epoch != listeningEpoch) return@startListening
            val current = _uiState.value as? OverlayUiState.Listening ?: return@startListening

            when (event) {
                is SpeechEvent.Ready -> {
                    _uiState.value = current.copy(isReady = true)
                }

                is SpeechEvent.RmsChanged -> {
                    _uiState.value = current.copy(rmsDb = event.rmsDb)
                }

                is SpeechEvent.LanguageDetected -> {
                    _uiState.value = current.copy(detectedLanguage = event.languageTag)
                }

                is SpeechEvent.PartialResult -> {
                    _uiState.value = current.copy(partialText = event.text)
                }

                is SpeechEvent.FinalResult -> {
                    val trimmed = event.text.trim()
                    if (trimmed.isEmpty()) {
                        invalidateListening()
                        _uiState.value = OverlayUiState.Editing(
                            draftText = current.partialText,
                            conversationId = current.conversationId,
                            replyToTurnId = current.replyToTurnId,
                            infoBanner = NO_MATCH_BANNER,
                        )
                        return@startListening
                    }

                    // Advance epoch immediately so duplicate/late final events never double-send.
                    listeningEpoch++
                    isListeningActive = false
                    if (current.replyToTurnId == null && tryHandleLocalAction(trimmed)) {
                        return@startListening
                    }
                    if (current.repliesToATurn && isCardStarting()) {
                        _uiState.value = OverlayUiState.Editing(trimmed, current.conversationId, current.replyToTurnId)
                        return@startListening
                    }
                    if (answers(trimmed, current.replyToTurnId)) return@startListening
                    // What goes along was seen above the words while they were said.
                    val message = cardChanges().messageOf(trimmed)
                    setFollowingActiveTurn(true)
                    pendingConversationId = current.conversationId
                    pendingReplyToTurnId = current.replyToTurnId
                    lastReceivedHapticTurnId = -1L
                    lastErrorHapticKey = null
                    _uiState.value = OverlayUiState.Streaming(
                        promptText = message.text,
                        conversationId = current.conversationId,
                    )
                    haptics.play(HapticCue.MESSAGE_SENT)
                    backend.startAsk(
                        text = message.text,
                        source = InputSource.VOICE,
                        replyToTurnId = current.replyToTurnId,
                        forceNew = current.replyToTurnId == null,
                        onSettled = message::settle,
                    )
                }

                is SpeechEvent.NoMatch -> {
                    invalidateListening()
                    _uiState.value = OverlayUiState.Editing(
                        draftText = current.partialText,
                        conversationId = current.conversationId,
                        replyToTurnId = current.replyToTurnId,
                        infoBanner = NO_MATCH_BANNER,
                    )
                }

                is SpeechEvent.Unavailable -> {
                    invalidateListening()
                    _uiState.value = OverlayUiState.Editing(
                        draftText = current.partialText,
                        conversationId = current.conversationId,
                        replyToTurnId = current.replyToTurnId,
                        infoBanner = event.reason,
                    )
                }

                is SpeechEvent.Error -> {
                    invalidateListening()
                    _uiState.value = OverlayUiState.Editing(
                        draftText = current.partialText,
                        conversationId = current.conversationId,
                        replyToTurnId = current.replyToTurnId,
                        infoBanner = event.message,
                    )
                }

                SpeechEvent.Interrupted,
                is SpeechEvent.ModelDownloading,
                is SpeechEvent.ModelDownloadComplete,
                is SpeechEvent.ModelDownloadFailed,
                -> Unit
            }
        }
    }

    private fun applyActiveTurnSnapshot(snapshot: ActiveTurnSnapshot) {
        when {
            snapshot.isRevoked -> {
                cancelSpeechAndDownload()
                _uiState.value = OverlayUiState.Error(
                    title = "Device revoked",
                    detail = snapshot.errorMessage ?: "Enroll again to continue.",
                    isRevoked = true,
                    retryPrompt = snapshot.promptText.takeIf { it.isNotBlank() && snapshot.startedBy == null },
                    replyToTurnId = pendingReplyToTurnId,
                    conversationId = snapshot.conversationId,
                )
                val errorKey = "revoked:${snapshot.turnId}"
                if (isSessionVisible && errorKey != lastErrorHapticKey) {
                    lastErrorHapticKey = errorKey
                    haptics.play(HapticCue.ERROR)
                }
            }

            snapshot.failReason == FailReason.CANCELLED -> {
                // The turn itself ends seconds later, when the prompt may already be another one.
                if (givenBackTurn == snapshot.startedAtMs) return
                givenBackTurn = snapshot.startedAtMs
                cancelSpeechAndDownload()
                setFollowingActiveTurn(false)
                _uiState.value = OverlayUiState.Editing(
                    draftText = if (snapshot.startedBy == null) snapshot.promptText else "",
                    conversationId = snapshot.conversationId,
                    replyToTurnId = pendingReplyToTurnId,
                    infoBanner = SharedCopy.shared.turn.cancelled,
                )
            }

            snapshot.failReason != null ||
                (!snapshot.isStreaming && !snapshot.isCompleted && snapshot.errorMessage != null) -> {
                cancelSpeechAndDownload()
                _uiState.value = OverlayUiState.Error(
                    title = SharedCopy.shared.fail.title(snapshot.failReason),
                    detail = snapshot.errorMessage ?: "Request failed.",
                    isRevoked = false,
                    cardTurnId = snapshot.startedBy?.turnId,
                    retryPrompt = snapshot.promptText.takeIf { it.isNotBlank() && snapshot.startedBy == null },
                    replyToTurnId = pendingReplyToTurnId,
                    conversationId = snapshot.conversationId,
                )
                val errorKey = "fail:${snapshot.turnId}:${snapshot.failReason}:${snapshot.errorMessage}"
                if (isSessionVisible && errorKey != lastErrorHapticKey) {
                    lastErrorHapticKey = errorKey
                    haptics.play(HapticCue.ERROR)
                }
            }

            snapshot.isCompleted -> {
                cancelSpeechAndDownload()
                pendingConversationId = snapshot.conversationId
                _uiState.value = OverlayUiState.Completed(
                    turnId = snapshot.turnId ?: 0L,
                    conversationId = snapshot.conversationId,
                    promptText = snapshot.promptText,
                    answerMarkdown = snapshot.streamedMarkdown,
                    widgets = snapshot.widgets,
                    statusNotes = snapshot.statusNotes,
                )
                val completedTurnId = snapshot.turnId ?: 0L
                if (isSessionVisible && snapshot.turnId != null && snapshot.turnId != lastSeenTurnId) {
                    lastSeenTurnId = snapshot.turnId
                    backend.markSeen(snapshot.conversationId, snapshot.turnId)
                }
                if (isSessionVisible && completedTurnId != lastReceivedHapticTurnId) {
                    lastReceivedHapticTurnId = completedTurnId
                    haptics.play(HapticCue.MESSAGE_RECEIVED)
                }
            }

            else -> {
                if (_uiState.value is OverlayUiState.Listening) {
                    invalidateListening()
                }
                setFollowingActiveTurn(true)
                pendingConversationId = snapshot.conversationId
                if (snapshot.isStreaming) {
                    lastErrorHapticKey = null
                }
                val before = _uiState.value
                val previous = before as? OverlayUiState.Streaming
                val isSameQuestion =
                    snapshot.pendingQuestion != null && previous?.pendingQuestion == snapshot.pendingQuestion
                val keepCancelling =
                    previous != null &&
                        previous.isCancelling &&
                        (previous.turnId == null || previous.turnId == snapshot.turnId)

                val sameConversation = previous != null &&
                    previous.conversationId != null &&
                    previous.conversationId == snapshot.conversationId
                // attachToConversation emits an empty placeholder before ThreadSnapshot arrives.
                val isAttachPlaceholder = sameConversation &&
                    snapshot.turnId == null &&
                    snapshot.promptText.isBlank() &&
                    snapshot.streamedMarkdown.isEmpty() &&
                    snapshot.pendingQuestion == null

                _uiState.value = OverlayUiState.Streaming(
                    promptText = snapshot.promptText.ifBlank {
                        if (sameConversation) previous.promptText else ""
                    },
                    turnId = snapshot.turnId ?: if (isAttachPlaceholder) previous.turnId else null,
                    conversationId = snapshot.conversationId,
                    progressStatus = snapshot.progressStatus
                        ?: if (isAttachPlaceholder) previous.progressStatus else null,
                    statusNotes = snapshot.statusNotes,
                    streamedMarkdown = snapshot.streamedMarkdown,
                    widgets = snapshot.widgets,
                    pendingQuestion = snapshot.pendingQuestion,
                    isSubmittingAnswer = isSameQuestion && previous?.isSubmittingAnswer == true,
                    lostAnswer = previous?.lostAnswer.takeIf { isSameQuestion },
                    clearedQuestion = snapshot.clearedQuestion,
                    isCancelling = keepCancelling,
                    draft = if (snapshot.startedBy != null) before.draft else "",
                )
                val pending = snapshot.pendingQuestion
                if (isSessionVisible && pending != null) {
                    val questionKey = snapshot.turnId to pending.askedAtMs
                    if (questionKey != lastQuestionHapticKey) {
                        lastQuestionHapticKey = questionKey
                        haptics.play(HapticCue.QUESTION_ASKED)
                    }
                }
            }
        }
    }

    private fun tryHandleLocalAction(trimmed: String): Boolean {
        val action = localPhraseRouter.match(trimmed) ?: return false
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        setFollowingActiveTurn(false)
        pendingConversationId = null
        pendingReplyToTurnId = null

        val result = executeLocalAction(action)
        result.fold(
            onSuccess = { headline ->
                val dismissMs = OverlayUiState.LocalActionConfirmed.AUTO_DISMISS_MS
                _uiState.value = OverlayUiState.LocalActionConfirmed(
                    promptText = trimmed,
                    headline = headline,
                    detail = null,
                    isError = false,
                    autoDismissMs = dismissMs,
                )
                haptics.play(HapticCue.LOCAL_ACTION_DONE)
                autoDismissJob = scope.launch {
                    delay(dismissMs)
                    _autoDismissEvents.tryEmit(Unit)
                }
            },
            onFailure = { error ->
                _uiState.value = OverlayUiState.LocalActionConfirmed(
                    promptText = trimmed,
                    headline = "Couldn't complete action",
                    detail = error.message,
                    isError = true,
                    autoDismissMs = 0L,
                )
                haptics.play(HapticCue.ERROR)
            },
        )
        return true
    }

    private fun launchLoadLatestPickedTurn(item: PickerConversation): Job = scope.launch {
        val result = backend.fetchConversation(item.conversationId, limit = 1)
        if (!isActive) return@launch
        result.fold(
            onSuccess = { loaded ->
                val latest = loaded.turns.lastOrNull()
                _uiState.update { state ->
                    if (state is OverlayUiState.Completed && state.conversationId == item.conversationId) {
                        if (latest != null) {
                            pendingReplyToTurnId = latest.id
                            state.copy(
                                turnId = latest.id,
                                promptText = latest.request.ifBlank { item.title },
                                answerMarkdown = latest.answer,
                                widgets = latest.widgets,
                                statusNotes = latest.statusNotes,
                                title = item.title,
                                isLoadingDetails = false,
                                errorDetail = latest.errorMessage?.takeIf { it.isNotBlank() }
                                    ?: item.errorPreview,
                            )
                        } else {
                            state.copy(isLoadingDetails = false)
                        }
                    } else {
                        state
                    }
                }
            },
            onFailure = { error ->
                _uiState.update { state ->
                    if (state is OverlayUiState.Completed && state.conversationId == item.conversationId) {
                        state.copy(
                            isLoadingDetails = false,
                            errorDetail = state.errorDetail
                                ?: if (state.answerMarkdown.isBlank()) {
                                    error.message?.takeIf { it.isNotBlank() }
                                } else {
                                    null
                                },
                        )
                    } else {
                        state
                    }
                }
            },
        )
    }

    private fun cancelPickerJobs(includeFeedRefresh: Boolean = false) {
        lastHoveredConversationId = null
        hoverPrefetchJob?.cancel()
        hoverPrefetchJob = null
        loadPickedConversationJob?.cancel()
        loadPickedConversationJob = null
        if (includeFeedRefresh) {
            feedRefreshJob?.cancel()
            feedRefreshJob = null
            _isPickerLoading.value = false
        }
    }

    private fun invalidateListening() {
        listeningEpoch++
        if (isListeningActive) {
            isListeningActive = false
            speechController.cancelListening()
        }
    }

    private fun cancelSpeechAndDownload() {
        supportCheckJob?.cancel()
        supportCheckJob = null
        downloadEpoch++
        invalidateListening()
    }

    private fun revokedErrorState(): OverlayUiState.Error = OverlayUiState.Error(
        title = "Device revoked",
        detail = "Enroll again to continue.",
        isRevoked = true,
    )

    private fun defaultLanguageTag(): String =
        defaultSpeechLanguages().first()

    private companion object {
        const val NO_MATCH_BANNER = "Didn't catch that — tap mic or type"
        const val OVERLAY_OPEN_HAPTIC_DELAY_MS = 35L
        const val PICKER_FEED_LIMIT = 20L
        const val HOVER_PREFETCH_DELAY_MS = 120L
        const val SEARCH_CONVERSATIONS_HOVER_ID = -1L
        const val QUEUED_PLACEHOLDER_ANSWER = "Queued — waiting for a slot…"
    }
}
