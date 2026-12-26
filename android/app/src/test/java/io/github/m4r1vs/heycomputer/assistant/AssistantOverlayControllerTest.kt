package io.github.m4r1vs.heycomputer.assistant

import io.github.m4r1vs.heycomputer.control.LocalAction
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class AssistantOverlayControllerTest {

    @Test
    fun showsNotEnrolledWhenDeviceNotEnrolled() = runTest {
        val backend = FakeBackend(initialEnrollment = EnrollmentState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            assertEquals(OverlayUiState.NotEnrolled, controller.uiState.value)
            assertEquals(0, speech.startListeningCalls)
        }
    }

    @Test
    fun showsPermissionNeededWhenMicDenied() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = false) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            assertEquals(OverlayUiState.PermissionNeeded, controller.uiState.value)
            assertEquals(0, speech.startListeningCalls)
        }
    }

    @Test
    fun listeningAutoSendsFinalSpeechAndStreamsToCompleted() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            assertTrue(controller.uiState.value is OverlayUiState.Listening)

            speech.emit(SpeechEvent.Ready)
            speech.emit(SpeechEvent.LanguageDetected("de-DE"))
            speech.emit(SpeechEvent.RmsChanged(4.5f))
            speech.emit(SpeechEvent.PartialResult("what's the weather"))
            val listening = controller.uiState.value as OverlayUiState.Listening
            assertTrue(listening.isReady)
            assertEquals("de-DE", listening.detectedLanguage)
            assertEquals(4.5f, listening.rmsDb)
            assertEquals("what's the weather", listening.partialText)

            speech.emit(SpeechEvent.FinalResult("what's the weather today"))
            advanceUntilIdle()

            assertEquals(1, backend.askCalls.size)
            assertEquals("what's the weather today", backend.askCalls[0].text)
            assertEquals(InputSource.VOICE, backend.askCalls[0].source)
            assertTrue(backend.askCalls[0].forceNew)
            assertNull(backend.askCalls[0].replyToTurnId)

            // First partial chunk arrives, then Reset clears it, then final answer completes.
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 42L,
                conversationId = 7L,
                promptText = "what's the weather today",
                progressStatus = "Checking forecast",
                streamedMarkdown = "stale draft",
                isStreaming = true,
            )
            advanceUntilIdle()
            var streaming = controller.uiState.value as OverlayUiState.Streaming
            assertEquals("stale draft", streaming.streamedMarkdown)

            // Simulate Reset clearing streamed chunks.
            backend.activeTurnFlow.value = streaming.let {
                ActiveTurnSnapshot(
                    turnId = 42L,
                    conversationId = 7L,
                    promptText = it.promptText,
                    progressStatus = "Formatting",
                    streamedMarkdown = "",
                    isStreaming = true,
                )
            }
            advanceUntilIdle()
            streaming = controller.uiState.value as OverlayUiState.Streaming
            assertEquals("", streaming.streamedMarkdown)

            val note = StatusNote(atMs = 1_000L, kind = StatusNoteKind.STATUS, text = "Done")
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 42L,
                conversationId = 7L,
                promptText = "what's the weather today",
                statusNotes = listOf(note),
                streamedMarkdown = "**Sunny**, 22°C",
                isStreaming = false,
                isCompleted = true,
            )
            advanceUntilIdle()

            val completed = controller.uiState.value as OverlayUiState.Completed
            assertEquals(42L, completed.turnId)
            assertEquals(7L, completed.conversationId)
            assertEquals("**Sunny**, 22°C", completed.answerMarkdown)
            assertEquals(listOf(note), completed.statusNotes)
        }
    }

    @Test
    fun tapToEditCancelsSttAndIgnoresLateFinalResult() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            speech.emit(SpeechEvent.PartialResult("remind me to"))

            val staleCallback = speech.lastListeningCallback!!
            controller.onTapToEdit()
            advanceUntilIdle()

            assertEquals(1, speech.cancelListeningCalls)
            val editing = controller.uiState.value as OverlayUiState.Editing
            assertEquals("remind me to", editing.draftText)

            // Deliver a late FinalResult directly to the captured callback (bypassing recognizer token).
            staleCallback(SpeechEvent.FinalResult("remind me to buy milk"))
            advanceUntilIdle()

            assertEquals(0, backend.askCalls.size)
            assertEquals(editing, controller.uiState.value)
        }
    }

    @Test
    fun noMatchTransitionsToEditingWithPartialText() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            speech.emit(SpeechEvent.PartialResult("maybe"))
            speech.emit(SpeechEvent.NoMatch)
            advanceUntilIdle()

            val editing = controller.uiState.value as OverlayUiState.Editing
            assertEquals("maybe", editing.draftText)
            assertEquals("Didn't catch that — tap mic or type", editing.infoBanner)
            assertEquals(0, backend.askCalls.size)
        }
    }

    @Test
    fun questionAnsweredThroughBackend() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val question = PendingQuestion(
            question = "Send the email?",
            kind = QuestionKind.YES_NO,
            askedAtMs = 100L,
        )
        backend.activeTurnFlow.value = ActiveTurnSnapshot(
            turnId = 9L,
            conversationId = 15L,
            promptText = "draft and send email",
            pendingQuestion = question,
            isStreaming = true,
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            val streaming = controller.uiState.value as OverlayUiState.Streaming
            assertEquals(question, streaming.pendingQuestion)

            controller.onAnswerQuestion("yes")
            advanceUntilIdle()

            assertEquals(listOf(15L to "yes"), backend.answerCalls)
            val updated = controller.uiState.value as OverlayUiState.Streaming
            assertNull(updated.pendingQuestion)
            assertFalse(updated.isSubmittingAnswer)
        }
    }

    @Test
    fun cancelTurnCallsBackendCancelTurn() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        backend.activeTurnFlow.value = ActiveTurnSnapshot(
            turnId = 88L,
            conversationId = 12L,
            promptText = "run full build",
            isStreaming = true,
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            controller.onCancelTurn()
            advanceUntilIdle()

            assertEquals(listOf(88L), backend.cancelCalls)

            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 88L,
                conversationId = 12L,
                promptText = "run full build",
                isStreaming = false,
                failReason = FailReason.CANCELLED,
            )
            advanceUntilIdle()

            val editing = controller.uiState.value as OverlayUiState.Editing
            assertEquals("run full build", editing.draftText)
            assertEquals("Cancelled", editing.infoBanner)
        }
    }

    @Test
    fun failedTurnUsesSharedCopyFailReasonTitles() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            controller.onSubmitTyped("do thing")
            advanceUntilIdle()

            val cases = listOf(
                FailReason.AGENT_DOWN to "Computer is not running",
                FailReason.AGENT_ERROR to "Computer refused the request",
                FailReason.EMPTY to "No answer",
                FailReason.TIMEOUT to "Request timed out",
                FailReason.DENIED to "Command refused",
                null to "Request failed",
            )
            for ((index, pair) in cases.withIndex()) {
                val (reason, expectedTitle) = pair
                backend.activeTurnFlow.value = ActiveTurnSnapshot(
                    turnId = 200L + index,
                    conversationId = 30L,
                    promptText = "do thing",
                    isStreaming = false,
                    failReason = reason,
                    errorMessage = "detail",
                )
                advanceUntilIdle()

                val error = controller.uiState.value as OverlayUiState.Error
                assertEquals("Unexpected title for $reason", expectedTitle, error.title)
            }
        }
    }

    @Test
    fun revokedErrorTransitionsToRevokedState() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            backend.enrollmentFlow.value = enrolledState().copy(revoked = true)
            advanceUntilIdle()

            val error = controller.uiState.value as OverlayUiState.Error
            assertTrue(error.isRevoked)
            assertEquals("Device revoked", error.title)
            assertTrue(speech.cancelListeningCalls >= 1)
        }
    }

    @Test
    fun modelDownloadingAutoTransitionsToListeningOnComplete() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController(
            supportStatus = SpeechSupportStatus(
                available = true,
                installedLanguages = emptyList(),
                supportedLanguages = listOf("en-US"),
                pendingLanguages = emptyList(),
                resolvedLanguageTag = "en-US",
                needsDownload = true,
            ),
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            var downloading = controller.uiState.value as OverlayUiState.ModelDownloading
            assertEquals("en-US", downloading.languageTag)
            assertEquals(1, speech.downloadModelCalls)

            speech.emitDownload(SpeechEvent.ModelDownloading("en-US", progressPercent = 45))
            downloading = controller.uiState.value as OverlayUiState.ModelDownloading
            assertEquals(45, downloading.progressPercent)

            speech.emitDownload(SpeechEvent.ModelDownloadComplete("en-US"))
            advanceUntilIdle()

            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertEquals(1, speech.startListeningCalls)
            assertEquals("en-US", speech.lastStartedLanguage)
        }
    }

    @Test
    fun unavailableSpeechFallsBackToEditing() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController(
            supportStatus = SpeechSupportStatus(
                available = false,
                installedLanguages = emptyList(),
                supportedLanguages = emptyList(),
                pendingLanguages = emptyList(),
                resolvedLanguageTag = null,
                needsDownload = false,
                errorMessage = "No on-device recognizer",
            ),
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            val editing = controller.uiState.value as OverlayUiState.Editing
            assertEquals("No on-device recognizer", editing.infoBanner)
            assertEquals(0, speech.startListeningCalls)
        }
    }

    private suspend fun withController(
        testScope: TestScope,
        backend: FakeBackend,
        speech: FakeSpeechController,
        hasPermission: Boolean,
        executeLocalAction: (LocalAction) -> Result<String> = {
            Result.failure(UnsupportedOperationException("No local executor"))
        },
        haptics: HapticsPlayer = RecordingHapticsPlayer(),
        block: suspend (AssistantOverlayController) -> Unit,
    ) {
        val controllerScope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScope.testScheduler))
        try {
            val controller = AssistantOverlayController(
                scope = controllerScope,
                backend = backend,
                speechController = speech,
                hasRecordAudioPermission = { hasPermission },
                executeLocalAction = executeLocalAction,
                haptics = haptics,
            )
            block(controller)
        } finally {
            controllerScope.cancel()
        }
    }

    @Test
    fun passesReadyBilingualSwitchLanguagesToSpeechController() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController(
            supportStatus = SpeechSupportStatus(
                available = true,
                installedLanguages = listOf("en-US", "de-DE"),
                supportedLanguages = listOf("en-US", "de-DE"),
                pendingLanguages = emptyList(),
                resolvedLanguageTag = "en-US",
                needsDownload = false,
                configuredLanguages = listOf("en-US", "de-DE"),
                readyLanguages = listOf("en-US", "de-DE"),
                missingLanguages = emptyList(),
            ),
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            assertEquals("en-US", speech.lastStartedLanguage)
            assertEquals(listOf("en-US", "de-DE"), speech.lastSwitchLanguages)
            val listening = controller.uiState.value as OverlayUiState.Listening
            assertEquals(listOf("en-US", "de-DE"), listening.activeLanguages)
            speech.emit(SpeechEvent.LanguageDetected("de-DE"))
            assertEquals("de-DE", (controller.uiState.value as OverlayUiState.Listening).detectedLanguage)
        }
    }

    @Test
    fun prepareForShowSynchronouslyClearsStaleCompletedStateAndIncrementsEpoch() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            val initialEpoch = controller.sessionEpoch.value
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 10L,
                conversationId = 2L,
                promptText = "old prompt",
                streamedMarkdown = "old answer",
                isStreaming = false,
                isCompleted = true,
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Completed)

            controller.onSessionHidden()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)

            controller.prepareForShow()
            assertEquals(initialEpoch + 1L, controller.sessionEpoch.value)
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
        }
    }

    @Test
    fun prepareForShowWithShowCompletedTurnDisplaysAnswerWithoutStartingMic() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 12L,
                conversationId = 4L,
                promptText = "Compare Instagram lists",
                streamedMarkdown = "Found 171 accounts.",
                isStreaming = false,
                isCompleted = true,
            )
            advanceUntilIdle()
            controller.onSessionHidden()

            controller.prepareForShow(showCompletedTurn = true)
            controller.onSessionShown(showCompletedTurn = true)
            advanceUntilIdle()

            val completed = controller.uiState.value as? OverlayUiState.Completed
            assertEquals("Found 171 accounts.", completed?.answerMarkdown)
            assertEquals(0, speech.startListeningCalls)
        }
    }

    @Test
    fun onSessionHiddenPreservesActiveStreamingTurn() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 11L,
                conversationId = 3L,
                promptText = "running prompt",
                streamedMarkdown = "partial",
                isStreaming = true,
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Streaming)

            controller.onSessionHidden()
            assertTrue(controller.uiState.value is OverlayUiState.Streaming)
        }
    }

    @Test
    fun localTimerPhraseInterceptsVoiceAndAutoDismisses() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val executed = mutableListOf<LocalAction>()
        withController(
            this,
            backend,
            speech,
            hasPermission = true,
            executeLocalAction = { action ->
                executed += action
                Result.success((action as LocalAction.SetTimer).confirmationHeadline)
            },
        ) { controller ->
            var dismissCount = 0
            val dismissJob = launch {
                controller.autoDismissEvents.collect { dismissCount++ }
            }
            try {
                controller.onSessionShown()
                advanceUntilIdle()
                speech.emit(SpeechEvent.FinalResult("Set a 5-minute timer."))
                advanceTimeBy(100L)

                assertEquals(0, backend.askCalls.size)
                assertEquals(1, executed.size)
                val confirmed = controller.uiState.value as OverlayUiState.LocalActionConfirmed
                assertFalse(confirmed.isError)
                assertEquals("5-minute timer set", confirmed.headline)
                assertEquals(0, dismissCount)

                advanceTimeBy(OverlayUiState.LocalActionConfirmed.AUTO_DISMISS_MS)
                assertEquals(1, dismissCount)
            } finally {
                dismissJob.cancel()
            }
        }
    }

    @Test
    fun localTimerPhraseInterceptsTypedAndSendToAssistantEscapeHatchWorks() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(
            this,
            backend,
            speech,
            hasPermission = true,
            executeLocalAction = { action ->
                Result.success((action as LocalAction.SetTimer).confirmationHeadline)
            },
        ) { controller ->
            var dismissCount = 0
            val dismissJob = launch {
                controller.autoDismissEvents.collect { dismissCount++ }
            }
            try {
                controller.onSessionShown()
                advanceUntilIdle()
                controller.onSubmitTyped("Stell einen 5-Minuten-Timer")
                advanceTimeBy(100L)

                assertEquals(0, backend.askCalls.size)
                val confirmed = controller.uiState.value as OverlayUiState.LocalActionConfirmed
                assertEquals("5-Minuten-Timer gestellt", confirmed.headline)

                controller.onSendLocalPromptToAssistant()
                advanceTimeBy(OverlayUiState.LocalActionConfirmed.AUTO_DISMISS_MS + 500L)

                assertEquals(0, dismissCount)
                assertEquals(1, backend.askCalls.size)
                assertEquals("Stell einen 5-Minuten-Timer", backend.askCalls[0].text)
                assertTrue(controller.uiState.value is OverlayUiState.Streaming)
            } finally {
                dismissJob.cancel()
            }
        }
    }

    @Test
    fun followUpTurnBypassesLocalFastPath() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val executed = mutableListOf<LocalAction>()
        withController(
            this,
            backend,
            speech,
            hasPermission = true,
            executeLocalAction = { action ->
                executed += action
                Result.success("ok")
            },
        ) { controller ->
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 55L,
                conversationId = 9L,
                promptText = "previous",
                streamedMarkdown = "answer",
                isStreaming = false,
                isCompleted = true,
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Completed)

            controller.onSubmitTyped("set a 5 minute timer")
            advanceUntilIdle()

            assertEquals(0, executed.size)
            assertEquals(1, backend.askCalls.size)
            assertEquals(55L, backend.askCalls[0].replyToTurnId)
        }
    }

    @Test
    fun localActionErrorStaysOpenWithoutAutoDismiss() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(
            this,
            backend,
            speech,
            hasPermission = true,
            executeLocalAction = { Result.failure(IllegalStateException("No clock app")) },
        ) { controller ->
            var dismissCount = 0
            val dismissJob = launch {
                controller.autoDismissEvents.collect { dismissCount++ }
            }
            try {
                controller.onSessionShown()
                advanceUntilIdle()
                controller.onSubmitTyped("set a 5 minute timer")
                advanceTimeBy(5_000L)

                val confirmed = controller.uiState.value as OverlayUiState.LocalActionConfirmed
                assertTrue(confirmed.isError)
                assertEquals("No clock app", confirmed.detail)
                assertEquals(0, dismissCount)
            } finally {
                dismissJob.cancel()
            }
        }
    }

    @Test
    fun overlayOpenHapticDelays35msAndCancelsOnFastHide() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        withController(this, backend, speech, hasPermission = true, haptics = haptics) { controller ->
            controller.onSessionShown()
            advanceTimeBy(34L)
            assertTrue(haptics.played.isEmpty())

            advanceTimeBy(2L)
            assertEquals(listOf(HapticCue.OVERLAY_OPEN), haptics.played)

            haptics.played.clear()
            controller.onSessionHidden()
            controller.onSessionShown()
            advanceTimeBy(15L)
            controller.onSessionHidden()
            advanceTimeBy(100L)
            assertTrue(haptics.played.isEmpty())
        }
    }

    @Test
    fun switchToTypingAndMessageSentAndReceivedHapticsFireWithoutDoubleReceive() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        withController(this, backend, speech, hasPermission = true, haptics = haptics) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            haptics.played.clear()

            controller.onTapToEdit()
            assertEquals(listOf(HapticCue.SWITCH_TO_TYPING), haptics.played)

            // Calling onSwitchToTyping while already Editing must not re-fire.
            controller.onSwitchToTyping()
            assertEquals(listOf(HapticCue.SWITCH_TO_TYPING), haptics.played)

            controller.onSubmitTyped("hello")
            assertEquals(listOf(HapticCue.SWITCH_TO_TYPING, HapticCue.MESSAGE_SENT), haptics.played)

            // Streaming turn emits, then completes twice with the same turnId.
            val completedSnapshot = ActiveTurnSnapshot(
                turnId = 101L,
                conversationId = 5L,
                promptText = "hello",
                streamedMarkdown = "world",
                isStreaming = false,
                isCompleted = true,
            )
            backend.activeTurnFlow.value = completedSnapshot
            advanceUntilIdle()
            backend.activeTurnFlow.value = completedSnapshot.copy(streamedMarkdown = "world!")
            advanceUntilIdle()

            assertEquals(
                listOf(
                    HapticCue.SWITCH_TO_TYPING,
                    HapticCue.MESSAGE_SENT,
                    HapticCue.MESSAGE_RECEIVED,
                ),
                haptics.played,
            )
        }
    }

    @Test
    fun localActionDonePlaysHapticOnSuccessAndErrorOnFailure() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        var shouldSucceed = true
        withController(
            this,
            backend,
            speech,
            hasPermission = true,
            executeLocalAction = { action ->
                if (shouldSucceed) {
                    Result.success((action as LocalAction.SetTimer).confirmationHeadline)
                } else {
                    Result.failure(IllegalStateException("Clock unavailable"))
                }
            },
            haptics = haptics,
        ) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            haptics.played.clear()

            controller.onSubmitTyped("set a 5 minute timer")
            advanceTimeBy(100L)
            assertEquals(listOf(HapticCue.LOCAL_ACTION_DONE), haptics.played)

            shouldSucceed = false
            controller.onSubmitTyped("set a 5 minute timer")
            advanceTimeBy(100L)
            assertEquals(listOf(HapticCue.LOCAL_ACTION_DONE, HapticCue.ERROR), haptics.played)
        }
    }

    private class RecordingHapticsPlayer : HapticsPlayer {
        val played = mutableListOf<HapticCue>()

        override fun play(cue: HapticCue) {
            played += cue
        }
    }

    private fun enrolledState(): EnrollmentState = EnrollmentState(
        dashboardBaseUrl = "https://example.invalid",
        apiBaseUrl = "https://api.example.invalid",
        deviceId = "dev-test",
        deviceName = "Pixel",
        activeKeyAlias = "alias-1",
        certPem = "-----BEGIN CERTIFICATE-----\ntest\n-----END CERTIFICATE-----",
        preferredLanguageTag = "en-US",
    )

    private data class AskCall(
        val text: String,
        val source: InputSource,
        val replyToTurnId: Long?,
        val forceNew: Boolean,
    )

    private class FakeSpeechController(
        private val supportStatus: SpeechSupportStatus = SpeechSupportStatus(
            available = true,
            installedLanguages = listOf("en-US"),
            supportedLanguages = listOf("en-US"),
            pendingLanguages = emptyList(),
            resolvedLanguageTag = "en-US",
            needsDownload = false,
        ),
    ) : SpeechController {
        var startListeningCalls: Int = 0
        var stopListeningCalls: Int = 0
        var cancelListeningCalls: Int = 0
        var downloadModelCalls: Int = 0
        var lastStartedLanguage: String? = null
        var lastSwitchLanguages: List<String> = emptyList()
        var lastListeningCallback: ((SpeechEvent) -> Unit)? = null
        var lastDownloadCallback: ((SpeechEvent) -> Unit)? = null

        override suspend fun checkSupport(preferredLanguageTag: String?): SpeechSupportStatus = supportStatus

        override fun downloadModel(languageTag: String, onEvent: (SpeechEvent) -> Unit) {
            downloadModelCalls++
            lastDownloadCallback = onEvent
        }

        override fun startListening(
            languageTag: String,
            switchLanguages: List<String>,
            onEvent: (SpeechEvent) -> Unit,
        ) {
            startListeningCalls++
            lastStartedLanguage = languageTag
            lastSwitchLanguages = switchLanguages
            lastListeningCallback = onEvent
        }

        override fun stopListening() {
            stopListeningCalls++
        }

        override fun cancelListening() {
            cancelListeningCalls++
        }

        override fun release() = Unit

        fun emit(event: SpeechEvent) {
            lastListeningCallback?.invoke(event)
        }

        fun emitDownload(event: SpeechEvent) {
            lastDownloadCallback?.invoke(event)
        }
    }

    private class FakeBackend(
        initialEnrollment: EnrollmentState,
    ) : HeyComputerBackend {
        val enrollmentFlow = MutableStateFlow(initialEnrollment)
        val connectionFlow = MutableStateFlow<WsConnectionState>(WsConnectionState.Disconnected)
        val activeTurnFlow = MutableStateFlow<ActiveTurnSnapshot?>(null)

        val askCalls = mutableListOf<AskCall>()
        val answerCalls = mutableListOf<Pair<Long, String>>()
        val cancelCalls = mutableListOf<Long>()

        override val enrollmentState: StateFlow<EnrollmentState> = enrollmentFlow
        override val connectionState: StateFlow<WsConnectionState> = connectionFlow
        override val activeTurn: StateFlow<ActiveTurnSnapshot?> = activeTurnFlow

        override fun startAsk(
            text: String,
            source: InputSource,
            replyToTurnId: Long?,
            forceNew: Boolean,
        ) {
            askCalls += AskCall(text, source, replyToTurnId, forceNew)
        }

        override fun attachToConversation(conversationId: Long) = Unit

        override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> {
            answerCalls += conversationId to answer
            return Result.success(Unit)
        }

        override suspend fun cancelTurn(turnId: Long): Result<Unit> {
            cancelCalls += turnId
            return Result.success(Unit)
        }

        override fun clearActiveTurn() {
            activeTurnFlow.value = null
        }

        override suspend fun fetchHistoryFeed(limit: Long): Result<Reply.HistoryFeed> =
            error("Not implemented in fake")

        override suspend fun fetchConversation(
            conversationId: Long,
            before: Long?,
            limit: Long,
        ): Result<LoadedTurns> = error("Not implemented in fake")

        override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> =
            error("Not implemented in fake")

        override suspend fun fetchStatus(): Result<Reply.Status> =
            error("Not implemented in fake")

        override suspend fun enroll(dashboardUrl: String, apiUrl: String, token: String): Result<DeviceRecord> =
            error("Not implemented in fake")

        override suspend fun verifyConnection(): Result<DeviceRecord> =
            error("Not implemented in fake")

        override suspend fun renewCertificateIfNeeded(force: Boolean): Result<Unit> =
            Result.success(Unit)

        override suspend fun unenroll() = Unit

        override suspend fun setPreferredLanguageTag(tag: String) {
            enrollmentFlow.value = enrollmentFlow.value.copy(preferredLanguageTag = tag)
        }

        override suspend fun setRemoteControlEnabled(enabled: Boolean) {
            enrollmentFlow.value = enrollmentFlow.value.copy(remoteControlEnabled = enabled)
        }

        override suspend fun setHapticsEnabled(enabled: Boolean) {
            enrollmentFlow.value = enrollmentFlow.value.copy(hapticsEnabled = enabled)
        }

        override suspend fun setAutoUpdateEnabled(enabled: Boolean) {
            enrollmentFlow.value = enrollmentFlow.value.copy(autoUpdateEnabled = enabled)
        }
    }
}
