package io.github.m4r1vs.heycomputer.assistant

import io.github.m4r1vs.heycomputer.control.LocalAction
import io.github.m4r1vs.heycomputer.control.LocalPhraseRouter
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.defaultSpeechLanguages
import io.github.m4r1vs.heycomputer.stt.parseConfiguredLanguages
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.StatusNote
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
        val pendingQuestion: PendingQuestion? = null,
        val isSubmittingAnswer: Boolean = false,
        val isCancelling: Boolean = false,
    ) : OverlayUiState

    data class Completed(
        val turnId: Long,
        val conversationId: Long?,
        val promptText: String,
        val answerMarkdown: String,
        val statusNotes: List<StatusNote> = emptyList(),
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
        val replyToTurnId: Long? = null,
        val conversationId: Long? = null,
    ) : OverlayUiState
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
) {
    private val _uiState = MutableStateFlow<OverlayUiState>(OverlayUiState.NotEnrolled)
    val uiState: StateFlow<OverlayUiState> = _uiState.asStateFlow()

    private val _sessionEpoch = MutableStateFlow(0L)
    val sessionEpoch: StateFlow<Long> = _sessionEpoch.asStateFlow()

    private val _autoDismissEvents = MutableSharedFlow<Unit>(extraBufferCapacity = 4)
    val autoDismissEvents: SharedFlow<Unit> = _autoDismissEvents.asSharedFlow()

    private var listeningEpoch: Long = 0L
    private var isListeningActive: Boolean = false
    private var downloadEpoch: Long = 0L
    private var supportCheckJob: Job? = null
    private var autoDismissJob: Job? = null
    private var suppressTerminalSnapshot: Boolean = false
    private var preparedForCurrentShow: Boolean = false
    private var pendingConversationId: Long? = null
    private var pendingReplyToTurnId: Long? = null
    private var lastDownloadLanguageTag: String? = null
    private var isSessionVisible: Boolean = false
    val isVisible: Boolean get() = isSessionVisible
    private var overlayOpenHapticJob: Job? = null
    private var lastReceivedHapticTurnId: Long = -1L
    private var lastQuestionHapticKey: Pair<Long?, Long>? = null
    private var lastErrorHapticKey: String? = null

    init {
        scope.launch {
            backend.enrollmentState.collect { enrollment ->
                if (enrollment.revoked) {
                    cancelSpeechAndDownload()
                    _uiState.value = revokedErrorState()
                }
            }
        }

        scope.launch {
            backend.activeTurn.collect { snapshot ->
                if (snapshot == null) return@collect
                if (
                    suppressTerminalSnapshot &&
                    !snapshot.isStreaming &&
                    snapshot.pendingQuestion == null &&
                    !snapshot.isRevoked
                ) {
                    return@collect
                }
                applyActiveTurnSnapshot(snapshot)
            }
        }
    }

    fun prepareForShow(showCompletedTurn: Boolean = false) {
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        overlayOpenHapticJob?.cancel()
        overlayOpenHapticJob = null
        preparedForCurrentShow = true
        _sessionEpoch.value += 1L
        pendingConversationId = null
        pendingReplyToTurnId = null

        val enrollment = backend.enrollmentState.value
        if (!enrollment.isEnrolled) {
            suppressTerminalSnapshot = true
            _uiState.value = if (enrollment.revoked) {
                revokedErrorState()
            } else {
                OverlayUiState.NotEnrolled
            }
            return
        }

        val active = backend.activeTurn.value
        val shouldShowActive = active != null && (
            active.isStreaming ||
                active.pendingQuestion != null ||
                (showCompletedTurn && (active.isCompleted || active.errorMessage != null))
            )
        if (shouldShowActive && active != null) {
            suppressTerminalSnapshot = false
            pendingConversationId = active.conversationId
            applyActiveTurnSnapshot(active)
            return
        }

        if (!hasRecordAudioPermission()) {
            suppressTerminalSnapshot = true
            _uiState.value = OverlayUiState.PermissionNeeded
            return
        }

        suppressTerminalSnapshot = true
        _uiState.value = defaultListeningState(enrollment.preferredLanguageTag)
    }

    fun onSessionShown(showCompletedTurn: Boolean = false) {
        if (!preparedForCurrentShow) {
            prepareForShow(showCompletedTurn = showCompletedTurn)
        }
        preparedForCurrentShow = false
        isSessionVisible = true
        overlayOpenHapticJob?.cancel()
        overlayOpenHapticJob = scope.launch {
            delay(OVERLAY_OPEN_HAPTIC_DELAY_MS)
            haptics.play(HapticCue.OVERLAY_OPEN)
        }

        val enrollment = backend.enrollmentState.value
        if (!enrollment.isEnrolled) return

        val active = backend.activeTurn.value
        if (
            active != null && (
                active.isStreaming ||
                    active.pendingQuestion != null ||
                    (showCompletedTurn && (active.isCompleted || active.errorMessage != null))
                )
        ) {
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
        // Release the mic and invalidate late callbacks, but keep any server stream running.
        cancelSpeechAndDownload()
        cancelAutoDismiss()

        val active = backend.activeTurn.value
        if (active == null || (!active.isStreaming && active.pendingQuestion == null)) {
            val enrollment = backend.enrollmentState.value
            suppressTerminalSnapshot = true
            pendingConversationId = null
            pendingReplyToTurnId = null
            _uiState.value = when {
                !enrollment.isEnrolled -> if (enrollment.revoked) revokedErrorState() else OverlayUiState.NotEnrolled
                !hasRecordAudioPermission() -> OverlayUiState.PermissionNeeded
                else -> defaultListeningState(enrollment.preferredLanguageTag)
            }
        }
    }

    private fun defaultListeningState(preferredLanguageTag: String): OverlayUiState.Listening =
        OverlayUiState.Listening(
            activeLanguages = parseConfiguredLanguages(preferredLanguageTag.ifBlank { null }),
        )

    fun onTapToEdit() {
        val current = _uiState.value as? OverlayUiState.Listening ?: return
        invalidateListening()
        cancelAutoDismiss()
        suppressTerminalSnapshot = true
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

    fun onSubmitTyped(text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return

        val current = _uiState.value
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

        cancelSpeechAndDownload()
        cancelAutoDismiss()
        if (replyToTurnId == null && tryHandleLocalAction(trimmed)) {
            return
        }
        suppressTerminalSnapshot = false
        pendingReplyToTurnId = replyToTurnId
        pendingConversationId = conversationId
        lastReceivedHapticTurnId = -1L
        lastErrorHapticKey = null
        _uiState.value = OverlayUiState.Streaming(
            promptText = trimmed,
            conversationId = conversationId,
        )
        haptics.play(HapticCue.MESSAGE_SENT)
        backend.startAsk(
            text = trimmed,
            source = InputSource.TYPED,
            replyToTurnId = replyToTurnId,
            forceNew = replyToTurnId == null,
        )
    }

    fun onSendLocalPromptToAssistant() {
        val promptText = (_uiState.value as? OverlayUiState.LocalActionConfirmed)?.promptText ?: return
        cancelAutoDismiss()
        suppressTerminalSnapshot = false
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
        if (!backend.enrollmentState.value.isEnrolled) {
            onSessionShown()
            return
        }
        startVoiceFlow(conversationId = conversationId, replyToTurnId = turnId)
    }

    fun onStartNewVoice() {
        if (!backend.enrollmentState.value.isEnrolled) {
            onSessionShown()
            return
        }
        startVoiceFlow(conversationId = null, replyToTurnId = null)
    }

    fun onSwitchToTyping() {
        val current = _uiState.value
        val wasEditing = current is OverlayUiState.Editing
        val draftText = (current as? OverlayUiState.Listening)?.partialText.orEmpty()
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
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        suppressTerminalSnapshot = true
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

        val prompt = current.retryPrompt?.trim()
        if (!prompt.isNullOrEmpty()) {
            suppressTerminalSnapshot = false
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
            )
        } else {
            startVoiceFlow(
                conversationId = current.conversationId,
                replyToTurnId = current.replyToTurnId,
            )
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
        val trimmed = answer.trim()
        if (trimmed.isEmpty() || current.isSubmittingAnswer) return

        _uiState.update { state ->
            if (state is OverlayUiState.Streaming) {
                state.copy(isSubmittingAnswer = true)
            } else {
                state
            }
        }
        scope.launch {
            val result = backend.answerQuestion(conversationId, trimmed)
            result.fold(
                onSuccess = {
                    _uiState.update { state ->
                        if (state is OverlayUiState.Streaming && state.conversationId == conversationId) {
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
                        if (state is OverlayUiState.Streaming) {
                            state.copy(
                                isSubmittingAnswer = false,
                                progressStatus = error.message ?: "Failed to submit answer",
                            )
                        } else {
                            state
                        }
                    }
                },
            )
        }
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
                            progressStatus = error.message ?: "Failed to cancel request",
                        )
                    } else {
                        state
                    }
                }
            }
        }
    }

    private fun startVoiceFlow(conversationId: Long?, replyToTurnId: Long?) {
        cancelSpeechAndDownload()
        cancelAutoDismiss()
        pendingConversationId = conversationId
        pendingReplyToTurnId = replyToTurnId
        suppressTerminalSnapshot = true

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
                    suppressTerminalSnapshot = false
                    pendingConversationId = current.conversationId
                    pendingReplyToTurnId = current.replyToTurnId
                    lastReceivedHapticTurnId = -1L
                    lastErrorHapticKey = null
                    _uiState.value = OverlayUiState.Streaming(
                        promptText = trimmed,
                        conversationId = current.conversationId,
                    )
                    haptics.play(HapticCue.MESSAGE_SENT)
                    backend.startAsk(
                        text = trimmed,
                        source = InputSource.VOICE,
                        replyToTurnId = current.replyToTurnId,
                        forceNew = current.replyToTurnId == null,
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
                    retryPrompt = snapshot.promptText.ifBlank { null },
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
                cancelSpeechAndDownload()
                _uiState.value = OverlayUiState.Editing(
                    draftText = snapshot.promptText,
                    conversationId = snapshot.conversationId,
                    replyToTurnId = pendingReplyToTurnId,
                    infoBanner = "Cancelled",
                )
            }

            snapshot.failReason != null ||
                (!snapshot.isStreaming && !snapshot.isCompleted && snapshot.errorMessage != null) -> {
                cancelSpeechAndDownload()
                _uiState.value = OverlayUiState.Error(
                    title = failReasonTitle(snapshot.failReason),
                    detail = snapshot.errorMessage ?: "Request failed.",
                    isRevoked = false,
                    retryPrompt = snapshot.promptText.ifBlank { null },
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
                    statusNotes = snapshot.statusNotes,
                )
                val completedTurnId = snapshot.turnId ?: 0L
                if (isSessionVisible && completedTurnId != lastReceivedHapticTurnId) {
                    lastReceivedHapticTurnId = completedTurnId
                    haptics.play(HapticCue.MESSAGE_RECEIVED)
                }
            }

            else -> {
                if (_uiState.value is OverlayUiState.Listening) {
                    invalidateListening()
                }
                suppressTerminalSnapshot = false
                pendingConversationId = snapshot.conversationId
                if (snapshot.isStreaming) {
                    lastErrorHapticKey = null
                }
                val previous = _uiState.value as? OverlayUiState.Streaming
                val keepSubmitting =
                    previous != null &&
                        previous.isSubmittingAnswer &&
                        snapshot.pendingQuestion != null &&
                        previous.pendingQuestion == snapshot.pendingQuestion
                val keepCancelling =
                    previous != null &&
                        previous.isCancelling &&
                        (previous.turnId == null || previous.turnId == snapshot.turnId)

                _uiState.value = OverlayUiState.Streaming(
                    promptText = snapshot.promptText,
                    turnId = snapshot.turnId,
                    conversationId = snapshot.conversationId,
                    progressStatus = snapshot.progressStatus,
                    statusNotes = snapshot.statusNotes,
                    streamedMarkdown = snapshot.streamedMarkdown,
                    pendingQuestion = snapshot.pendingQuestion,
                    isSubmittingAnswer = keepSubmitting,
                    isCancelling = keepCancelling,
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
        suppressTerminalSnapshot = true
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

    private fun failReasonTitle(reason: FailReason?): String = when (reason) {
        FailReason.TIMEOUT -> "Timed out"
        FailReason.LIMIT_REACHED -> "Limit reached"
        FailReason.AGENT_DOWN -> "Assistant offline"
        FailReason.KEYRING_LOCKED -> "Keyring locked"
        FailReason.AGENT_ERROR -> "Assistant error"
        FailReason.DENIED -> "Request denied"
        FailReason.EMPTY -> "Empty response"
        FailReason.UNCONFIGURED -> "Server unconfigured"
        FailReason.NETWORK_ERROR -> "Network error"
        FailReason.CANCELLED -> "Cancelled"
        null -> "Request failed"
    }

    private companion object {
        const val NO_MATCH_BANNER = "Didn't catch that — tap mic or type"
        const val OVERLAY_OPEN_HAPTIC_DELAY_MS = 35L
    }
}
