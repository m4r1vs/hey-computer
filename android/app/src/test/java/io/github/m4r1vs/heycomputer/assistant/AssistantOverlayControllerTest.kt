package io.github.m4r1vs.heycomputer.assistant

import io.github.m4r1vs.heycomputer.control.LocalAction
import androidx.compose.runtime.snapshots.Snapshot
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
import io.github.m4r1vs.heycomputer.widget.Card
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardKey
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.wire.DeviceRecord
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import io.github.m4r1vs.heycomputer.wire.TurnWidget
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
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
            assertEquals("read here, so seen everywhere", listOf(42L), backend.seenTurns)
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
    fun pushedBackOrbSendsNothingThatIsRecognizedLate() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            speech.emit(SpeechEvent.PartialResult("delete all"))
            val before = controller.uiState.value

            controller.onPushedBack()
            assertEquals(1, speech.cancelListeningCalls)
            assertEquals(0, speech.stopListeningCalls)

            speech.emit(SpeechEvent.FinalResult("delete all my notes"))
            advanceUntilIdle()

            assertEquals(0, backend.askCalls.size)
            assertEquals(before, controller.uiState.value)
        }
    }

    @Test
    fun pushedBackOrbDoesNotStartToListen() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            controller.onPushedBack()
            advanceUntilIdle()

            assertEquals(0, speech.startListeningCalls)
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
        backend.connectionFlow.value = CONNECTED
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
            controller.onSessionShown(showActiveTurn = true)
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
    fun aQuestionIsAnsweredByVoice() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = CONNECTED
        val speech = FakeSpeechController()
        val open = asking("Which address?", askedAtMs = 1L)
        backend.activeTurnFlow.value = open
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            controller.onStartFollowUpVoice(requireNotNull(open.turnId), open.conversationId)
            advanceUntilIdle()
            speech.lastListeningCallback?.invoke(SpeechEvent.FinalResult("From home"))
            advanceUntilIdle()

            assertEquals(listOf(open.conversationId to "From home"), backend.answerCalls)
            assertEquals(0, backend.askCalls.size)
            assertEquals(open.promptText, (controller.uiState.value as OverlayUiState.Streaming).promptText)
        }
    }

    @Test
    fun failedAnswerKeepsTheQuestionAndTheStep() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = CONNECTED
        val asking = asking("Buy milk?", askedAtMs = 1L)
        backend.activeTurnFlow.value = asking
        backend.answerResult = Result.failure(IllegalStateException("Cannot reach the server"))
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            controller.onAnswerQuestion("yes")
            advanceUntilIdle()
            // The next step is no reason why it failed, and does not take the reason away.
            backend.activeTurnFlow.value = asking.copy(progressStatus = "Still waiting")
            advanceUntilIdle()

            val failed = controller.uiState.value as OverlayUiState.Streaming
            assertEquals("yes" to "Cannot reach the server", failed.lostAnswer?.run { text to problem })
            assertEquals("Still waiting", failed.progressStatus)
            assertEquals(asking.pendingQuestion, failed.pendingQuestion)
            assertFalse(failed.isSubmittingAnswer)

            backend.answerResult = Result.success(Unit)
            controller.onAnswerQuestion("yes")
            advanceUntilIdle()
            val answered = controller.uiState.value as OverlayUiState.Streaming
            assertNull(answered.lostAnswer)
            assertNull(answered.pendingQuestion)
        }
    }

    @Test
    fun resultOfAnAnswerDoesNotTouchTheNextQuestion() = runTest {
        for (result in listOf(Result.success(Unit), Result.failure(IllegalStateException("Too late")))) {
            val backend = FakeBackend(initialEnrollment = enrolledState())
            backend.connectionFlow.value = CONNECTED
            val next = asking("Oat milk?", askedAtMs = 2L)
            backend.activeTurnFlow.value = asking("Buy milk?", askedAtMs = 1L)
            withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
                controller.onSessionShown(showActiveTurn = true)
                advanceUntilIdle()
                backend.answerResult = result
                backend.beforeAnswer = {
                    backend.activeTurnFlow.value = next
                    delay(1)
                }
                controller.onAnswerQuestion("yes")
                advanceUntilIdle()

                val streaming = controller.uiState.value as OverlayUiState.Streaming
                assertEquals(next.pendingQuestion, streaming.pendingQuestion)
                assertNull(streaming.lostAnswer)
                assertFalse(streaming.isSubmittingAnswer)
            }
        }
    }

    @Test
    fun answerWithoutAConnectionIsNotKeptForLater() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.activeTurnFlow.value = asking("Buy milk?", askedAtMs = 1L)
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            controller.onAnswerQuestion("yes")
            advanceUntilIdle()
            backend.connectionFlow.value = CONNECTED
            advanceUntilIdle()

            assertEquals(0, backend.answerCalls.size)
            val streaming = controller.uiState.value as OverlayUiState.Streaming
            assertFalse(streaming.isSubmittingAnswer)
            assertEquals("yes", streaming.lostAnswer?.text)
        }
    }

    @Test
    fun aQuestionWhoseViewBrokeOffDoesNotKeepTheMicrophoneOff() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val open = asking("Buy milk?", askedAtMs = 1L)
        backend.activeTurnFlow.value = open
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            backend.activeTurnFlow.value = open.copy(isStreaming = false, errorMessage = "Connection lost")
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Error)

            controller.onSessionHidden()
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
        }
    }

    @Test
    fun theEndOfACancelledTurnDoesNotTakeBackWhatWasTyped() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val turn = ActiveTurnSnapshot(turnId = 5L, conversationId = 6L, promptText = "book a tabel", startedAtMs = 1L)
        backend.activeTurnFlow.value = turn
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            val cancelled = turn.copy(isStreaming = false, failReason = FailReason.CANCELLED)
            backend.activeTurnFlow.value = cancelled
            advanceUntilIdle()
            controller.onDraftChanged("book a table")
            backend.activeTurnFlow.value = cancelled.copy(errorMessage = "The request was cancelled.")
            advanceUntilIdle()

            assertEquals("book a table", (controller.uiState.value as OverlayUiState.Editing).draftText)
        }
    }

    @Test
    fun whatFailedCanBeTypedInstead() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val turn = ActiveTurnSnapshot(turnId = 5L, conversationId = 6L, promptText = "a long request")
        backend.activeTurnFlow.value = turn
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            backend.activeTurnFlow.value = turn.copy(isStreaming = false, errorMessage = "Connection lost")
            advanceUntilIdle()
            controller.onSwitchToTyping()

            assertEquals("a long request", (controller.uiState.value as OverlayUiState.Editing).draftText)
        }
    }

    @Test
    fun withoutAConnectionTheTurnIsNotGivenUpForANudge() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = WsConnectionState.Connecting
        backend.activeTurnFlow.value = ActiveTurnSnapshot(turnId = 9L, conversationId = 15L, promptText = "plan a trip")
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            controller.onSubmitTyped("by train")
            advanceUntilIdle()

            assertEquals(0, backend.askCalls.size)
            assertEquals(9L, (controller.uiState.value as OverlayUiState.Streaming).turnId)
        }
    }

    @Test
    fun whatIsTypedWhileATurnRunsSteersIt() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = CONNECTED
        backend.activeTurnFlow.value = ActiveTurnSnapshot(turnId = 9L, conversationId = 15L, promptText = "plan a trip")
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            controller.onSubmitTyped(" by train ")
            advanceUntilIdle()

            val call = backend.askCalls.single()
            assertEquals(AskCall("by train", InputSource.TYPED, 9L, forceNew = false, isNudge = true), call)
            val streaming = controller.uiState.value as OverlayUiState.Streaming
            assertEquals("by train", streaming.promptText)
            assertEquals(15L, streaming.conversationId)
            assertNull(streaming.turnId)
            // Not before the server knows of it.
            controller.onSubmitTyped("no, by bike")
            assertEquals(1, backend.askCalls.size)
        }
    }

    @Test
    fun aNudgeIsNeverTheAnswerToAQuestion() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = CONNECTED
        backend.activeTurnFlow.value = asking("Delete all of it?", askedAtMs = 1L)
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            controller.onSubmitTyped("and hurry")
            advanceUntilIdle()

            assertEquals(0, backend.askCalls.size)
            assertEquals(0, backend.answerCalls.size)
        }
    }

    @Test
    fun whatIsBeingWrittenOutlivesTheTurnButNotTheConversation() {
        val running = OverlayUiState.Streaming(promptText = "a", turnId = null)
        val accepted = running.copy(turnId = 9L)
        val done = OverlayUiState.Completed(turnId = 9L, conversationId = 15L, promptText = "a", answerMarkdown = "b")
        assertTrue(accepted.goesOnFrom(running))
        assertTrue(done.goesOnFrom(accepted))
        assertTrue(done.copy(turnId = 12L).goesOnFrom(done))
        assertFalse(done.copy(turnId = 12L, conversationId = 16L).goesOnFrom(done))
        assertFalse(OverlayUiState.Listening().goesOnFrom(done))
        assertFalse(done.goesOnFrom(null))
    }

    private fun asking(question: String, askedAtMs: Long) = ActiveTurnSnapshot(
        turnId = 77L,
        conversationId = 15L,
        promptText = "shopping",
        isStreaming = true,
        pendingQuestion = PendingQuestion(question = question, kind = QuestionKind.YES_NO, askedAtMs = askedAtMs),
    )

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
            controller.onSessionShown(showActiveTurn = true)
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
            assertEquals("Stopped", editing.infoBanner)
        }
    }

    /** A brief on the screen, and then the turn that its card has started. */
    private suspend fun TestScope.withCardTurn(check: suspend (AssistantOverlayController, FakeBackend) -> Unit) {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.activeTurnFlow.value = ActiveTurnSnapshot(
            turnId = 11L,
            conversationId = 11L,
            promptText = "Morning brief",
            streamedMarkdown = "::widget[plan]",
            isStreaming = false,
            isCompleted = true,
        )
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown(showCompletedTurn = true)
            advanceUntilIdle()
            controller.onCardStartsTurn()
            backend.activeTurnFlow.value = CARD_TURN
            advanceUntilIdle()
            assertEquals("Activate plan", (controller.uiState.value as OverlayUiState.Streaming).promptText)
            check(controller, backend)
        }
    }

    @Test
    fun aTurnThatACardStartedIsShownToItsEnd() = runTest {
        withCardTurn { controller, backend ->
            backend.activeTurnFlow.value =
                CARD_TURN.copy(isStreaming = false, isCompleted = true, streamedMarkdown = "Activated")
            advanceUntilIdle()
            assertEquals("Activated", (controller.uiState.value as OverlayUiState.Completed).answerMarkdown)
            assertTrue(backend.askCalls.isEmpty())
        }
    }

    /** Its words without the ticks of the card would be another request. */
    @Test
    fun aFailedTurnOfACardLeadsBackToTheCard() = runTest {
        withCardTurn { controller, backend ->
            backend.fetchTurnResults[11L] = Result.success(
                TurnRecord(
                    id = 11L,
                    lane = Lane.THREAD,
                    status = TurnStatus.COMPLETED,
                    conversationId = 11L,
                    createdAtMs = 1L,
                    request = "Morning brief",
                    answer = "::widget[plan]",
                ),
            )
            backend.activeTurnFlow.value = CARD_TURN.copy(isStreaming = false, errorMessage = "Connection lost")
            advanceUntilIdle()
            assertNull((controller.uiState.value as OverlayUiState.Error).retryPrompt)
            controller.onRetry()
            advanceUntilIdle()
            val shown = controller.uiState.value as OverlayUiState.Completed
            assertEquals(11L, shown.turnId)
            assertEquals("::widget[plan]", shown.answerMarkdown)
            assertTrue(backend.askCalls.isEmpty())
        }
    }

    @Test
    fun aCancelledTurnOfACardLeavesNothingToSend() = runTest {
        withCardTurn { controller, backend ->
            backend.activeTurnFlow.value = CARD_TURN.copy(isStreaming = false, failReason = FailReason.CANCELLED)
            advanceUntilIdle()
            assertEquals("", (controller.uiState.value as OverlayUiState.Editing).draftText)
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
        cardInputs: CardInputs = CardInputs(),
        isCardStarting: () -> Boolean = { false },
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
                cardInputs = cardInputs,
                isCardStarting = isCardStarting,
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
            controller.onSessionShown(showCompletedTurn = true)
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Completed)

            controller.onSessionHidden()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)

            controller.prepareForShow()
            assertEquals(initialEpoch + 2L, controller.sessionEpoch.value)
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
            assertTrue(controller.isViewingActiveTurn.value)
        }
    }

    @Test
    fun onSessionHiddenResetsUiStateEvenWhenTurnIsLive() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            val running = ActiveTurnSnapshot(
                turnId = 11L,
                conversationId = 3L,
                promptText = "running prompt",
                streamedMarkdown = "partial",
                isStreaming = true,
            )
            backend.activeTurnFlow.value = running
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Streaming)
            assertTrue(controller.isViewingActiveTurn.value)

            controller.onSessionHidden()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertFalse(controller.isViewingActiveTurn.value)
            assertEquals(0, backend.clearActiveTurnCalls)
            assertTrue(backend.activeTurnFlow.value?.isLive == true)

            // Subsequent background streaming deltas must not repopulate the hidden overlay state.
            backend.activeTurnFlow.value = running.copy(streamedMarkdown = "partial + more")
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertFalse(controller.isViewingActiveTurn.value)
        }
    }

    @Test
    fun freshOpenStartsListeningAndIgnoresBackgroundTurnDeltas() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val background = ActiveTurnSnapshot(
            turnId = 41L,
            conversationId = 9L,
            promptText = "Research flights",
            streamedMarkdown = "Checking fares",
            isStreaming = true,
        )
        backend.activeTurnFlow.value = background
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.prepareForShow()
            controller.onSessionShown()
            advanceUntilIdle()

            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertEquals(1, speech.startListeningCalls)
            assertFalse(controller.isViewingActiveTurn.value)

            // Live deltas, questions, and completion from the background turn must not hijack listening.
            backend.activeTurnFlow.value = background.copy(
                progressStatus = "Comparing airlines",
                streamedMarkdown = "Checking fares\nFound 3 options",
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertEquals(0, speech.cancelListeningCalls)
            assertFalse(controller.isViewingActiveTurn.value)

            backend.activeTurnFlow.value = background.copy(
                pendingQuestion = PendingQuestion("Direct flights only?", QuestionKind.YES_NO, askedAtMs = 10L),
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertFalse(controller.isViewingActiveTurn.value)

            controller.onTapToEdit()
            assertTrue(controller.uiState.value is OverlayUiState.Editing)
            backend.activeTurnFlow.value = background.copy(
                isStreaming = false,
                isCompleted = true,
                streamedMarkdown = "Final flight list",
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Editing)
            assertFalse(controller.isViewingActiveTurn.value)

            // Submitting a new prompt from this fresh session starts a new turn and views it.
            controller.onSubmitTyped("What time is it?")
            advanceUntilIdle()
            assertEquals(1, backend.askCalls.size)
            assertEquals("What time is it?", backend.askCalls[0].text)
            assertTrue(backend.askCalls[0].forceNew)
            assertTrue(controller.isViewingActiveTurn.value)
            assertTrue(controller.uiState.value is OverlayUiState.Streaming)

            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 42L,
                conversationId = 10L,
                promptText = "What time is it?",
                streamedMarkdown = "It is 09:00.",
                isStreaming = false,
                isCompleted = true,
            )
            advanceUntilIdle()
            assertEquals("It is 09:00.", (controller.uiState.value as OverlayUiState.Completed).answerMarkdown)
            assertTrue(controller.isViewingActiveTurn.value)
        }
    }

    @Test
    fun localTimerDuringBackgroundTurnDoesNotGetHijacked() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val background = ActiveTurnSnapshot(
            turnId = 51L,
            conversationId = 11L,
            promptText = "Long background task",
            isStreaming = true,
        )
        backend.activeTurnFlow.value = background
        withController(
            this,
            backend,
            speech,
            hasPermission = true,
            executeLocalAction = { action ->
                Result.success((action as LocalAction.SetTimer).confirmationHeadline)
            },
        ) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            speech.emit(SpeechEvent.FinalResult("Set a 5-minute timer."))
            advanceTimeBy(100L)

            assertTrue(controller.uiState.value is OverlayUiState.LocalActionConfirmed)
            assertFalse(controller.isViewingActiveTurn.value)

            backend.activeTurnFlow.value = background.copy(streamedMarkdown = "Still working")
            advanceTimeBy(100L)
            assertTrue(controller.uiState.value is OverlayUiState.LocalActionConfirmed)
            assertFalse(controller.isViewingActiveTurn.value)
        }
    }

    @Test
    fun programmaticShowActiveTurnSurvivesCompletionBetweenPrepareAndShow() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val live = ActiveTurnSnapshot(
            turnId = 61L,
            conversationId = 12L,
            promptText = "Confirm order",
            pendingQuestion = PendingQuestion("Proceed?", QuestionKind.YES_NO, askedAtMs = 1L),
            isStreaming = true,
        )
        backend.activeTurnFlow.value = live
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.prepareForShow(showActiveTurn = true)
            assertTrue(controller.uiState.value is OverlayUiState.Streaming)
            assertFalse(controller.isViewingActiveTurn.value)

            // Turn finishes in the narrow window between onPrepareShow and onShow.
            backend.activeTurnFlow.value = live.copy(
                pendingQuestion = null,
                isStreaming = false,
                isCompleted = true,
                streamedMarkdown = "Order placed.",
            )
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Completed)

            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            assertEquals("Order placed.", (controller.uiState.value as OverlayUiState.Completed).answerMarkdown)
            assertEquals(0, speech.startListeningCalls)
            assertTrue(controller.isViewingActiveTurn.value)
        }
    }

    @Test
    fun programmaticShowFlagsMatchOnlyRequestedTurnKind() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 71L,
                conversationId = 13L,
                promptText = "Done",
                streamedMarkdown = "Answer",
                isStreaming = false,
                isCompleted = true,
            )
            controller.onSessionShown(showActiveTurn = true, showCompletedTurn = false)
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertFalse(controller.isViewingActiveTurn.value)

            controller.onSessionHidden()
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 72L,
                conversationId = 14L,
                promptText = "Still running",
                isStreaming = true,
            )
            controller.onSessionShown(showActiveTurn = false, showCompletedTurn = true)
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
            assertFalse(controller.isViewingActiveTurn.value)
        }
    }

    @Test
    fun isViewingActiveTurnTracksPickerCancelAndFollowUpTransitions() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val background = ActiveTurnSnapshot(
            turnId = 81L,
            conversationId = 20L,
            promptText = "Background job",
            isStreaming = true,
        )
        backend.activeTurnFlow.value = background
        backend.cachedConversations[8L] = LoadedTurns(
            turns = listOf(sampleTurn(id = 82L, conversationId = 8L, request = "Old", answer = "Done")),
        )
        val pickedCompleted = PickerConversation(
            conversationId = 8L,
            latestTurnId = 82L,
            title = "Old",
            subtitle = "Done",
            ageOrElapsed = "5m",
            status = TurnStatus.COMPLETED,
            isActive = false,
        )
        val pickedRunning = PickerConversation(
            conversationId = 20L,
            latestTurnId = 81L,
            title = "Background job",
            subtitle = "Working",
            ageOrElapsed = "10s",
            status = TurnStatus.RUNNING,
            isActive = true,
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            assertFalse(controller.isViewingActiveTurn.value)

            // Picking a completed thread stays detached from the background running turn.
            controller.onSelectPickedConversation(pickedCompleted)
            assertFalse(controller.isViewingActiveTurn.value)
            backend.activeTurnFlow.value = background.copy(streamedMarkdown = "Background progress")
            advanceUntilIdle()
            assertEquals(82L, (controller.uiState.value as OverlayUiState.Completed).turnId)
            assertFalse(controller.isViewingActiveTurn.value)

            // Picking a running thread attaches and marks the active turn as viewed until hidden.
            controller.onSelectPickedConversation(pickedRunning)
            assertTrue(controller.isViewingActiveTurn.value)
            controller.onSessionHidden()
            assertFalse(controller.isViewingActiveTurn.value)

            // Cancelling a viewed live turn transitions to Editing and clears isViewingActiveTurn.
            backend.activeTurnFlow.value = background
            controller.onSessionShown(showActiveTurn = true)
            advanceUntilIdle()
            assertTrue(controller.isViewingActiveTurn.value)
            backend.activeTurnFlow.value = background.copy(isStreaming = false, failReason = FailReason.CANCELLED)
            advanceUntilIdle()
            assertTrue(controller.uiState.value is OverlayUiState.Editing)
            assertFalse(controller.isViewingActiveTurn.value)

            // Starting follow-up voice from a viewed completed turn clears isViewingActiveTurn until sent.
            backend.activeTurnFlow.value = background.copy(isStreaming = false, isCompleted = true, streamedMarkdown = "All set")
            controller.onSessionHidden()
            controller.onSessionShown(showCompletedTurn = true)
            advanceUntilIdle()
            assertTrue(controller.isViewingActiveTurn.value)

            controller.onStartFollowUpVoice(81L, 20L)
            advanceUntilIdle()
            assertFalse(controller.isViewingActiveTurn.value)
            speech.emit(SpeechEvent.FinalResult("Thanks, one more thing"))
            advanceUntilIdle()
            assertTrue(controller.isViewingActiveTurn.value)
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
            controller.onSessionShown(showCompletedTurn = true)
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

    @Test
    fun onSessionShownPrefetchesFeedAndExposesPickerConversations() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.historyFeedResult = Result.success(
            Reply.HistoryFeed(
                nowMs = 1_000L,
                activeThreads = listOf(
                    sampleActiveThread(
                        id = 2021L,
                        conversationId = 202L,
                        status = TurnStatus.RUNNING,
                        title = "Compare quotes",
                        latestStatus = "Reading quote-2.pdf",
                    ),
                ),
                items = listOf(
                    sampleHistoryItem(
                        id = 71L,
                        conversationId = 7L,
                        title = "Next train",
                        answerPreview = "Leaves at 08:52.",
                    ),
                ),
            ),
        )
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            assertEquals(listOf(20L), backend.historyFeedLimits)
            assertFalse(controller.isPickerLoading.value)
            assertEquals(listOf(202L, 7L), controller.pickerConversations.value.map { it.conversationId })
        }
    }

    @Test
    fun onPickerEngagedCancelsSttAndPlaysPickerOpen() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        withController(this, backend, speech, hasPermission = true, haptics = haptics) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            haptics.played.clear()

            controller.onPickerEngaged()
            advanceUntilIdle()

            assertEquals(1, speech.cancelListeningCalls)
            assertEquals(listOf(HapticCue.PICKER_OPEN), haptics.played)
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
        }
    }

    @Test
    fun onPickerHoverPlaysTickOncePerDistinctIdAndDebouncesPrefetch() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.cachedConversations[10L] = LoadedTurns(listOf(sampleTurn(id = 101L, conversationId = 10L)))
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        withController(this, backend, speech, hasPermission = true, haptics = haptics) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            haptics.played.clear()

            controller.onPickerHover(20L)
            controller.onPickerHover(20L)
            assertEquals(listOf(HapticCue.PICKER_TICK), haptics.played)

            // Before 120ms debounce elapses, scrubbing to another item cancels prefetch for 20L.
            advanceTimeBy(60L)
            assertTrue(backend.fetchConversationCalls.isEmpty())

            controller.onPickerHover(30L)
            assertEquals(listOf(HapticCue.PICKER_TICK, HapticCue.PICKER_TICK), haptics.played)

            advanceTimeBy(121L)
            assertEquals(listOf(Triple(30L, null, 1L)), backend.fetchConversationCalls)

            // Hovering an already-cached conversation plays a tick without prefetching.
            controller.onPickerHover(10L)
            advanceTimeBy(200L)
            assertEquals(3, haptics.played.size)
            assertEquals(listOf(Triple(30L, null, 1L)), backend.fetchConversationCalls)

            // Hovering "Search conversations" plays a tick once without prefetching.
            controller.onPickerHoverSearchConversations()
            controller.onPickerHoverSearchConversations()
            advanceTimeBy(200L)
            assertEquals(4, haptics.played.size)
            assertEquals(listOf(Triple(30L, null, 1L)), backend.fetchConversationCalls)

            // Leaving hover targets plays no haptic.
            controller.onPickerHover(null)
            assertEquals(4, haptics.played.size)
        }
    }

    @Test
    fun onPickerCancelledRestartsVoiceListeningAndCancelsHoverPrefetch() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            assertEquals(1, speech.startListeningCalls)

            controller.onPickerEngaged()
            controller.onPickerHover(20L)
            advanceTimeBy(50L)
            controller.onPickerCancelled()
            advanceTimeBy(200L)
            advanceUntilIdle()

            assertTrue(backend.fetchConversationCalls.isEmpty())
            assertEquals(2, speech.startListeningCalls)
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
        }
    }

    @Test
    fun onSelectPickedConversationShowsPreviewThenUpgradesFromFetch() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val note = StatusNote(atMs = 500L, kind = StatusNoteKind.STATUS, text = "Checked schedule")
        backend.fetchConversationResults[7L] = Result.success(
            LoadedTurns(
                turns = listOf(
                    sampleTurn(
                        id = 71L,
                        conversationId = 7L,
                        request = "When does the next train leave?",
                        answer = "The next train leaves at **08:52**.",
                        statusNotes = listOf(note),
                    ),
                ),
            ),
        )
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        val picked = PickerConversation(
            conversationId = 7L,
            latestTurnId = 71L,
            title = "Next train",
            subtitle = "Short preview",
            ageOrElapsed = "12m",
            status = TurnStatus.COMPLETED,
            isActive = false,
            requestPreview = "Next train?",
            answerPreview = "Short preview",
        )
        withController(this, backend, speech, hasPermission = true, haptics = haptics) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            haptics.played.clear()

            controller.onSelectPickedConversation(picked)

            assertEquals(listOf(HapticCue.PICKER_SELECT), haptics.played)
            val loading = controller.uiState.value as OverlayUiState.Completed
            assertTrue(loading.isLoadingDetails)
            assertEquals("Next train?", loading.promptText)
            assertEquals("Short preview", loading.answerMarkdown)
            assertEquals("Next train", loading.title)

            advanceUntilIdle()

            assertEquals(listOf(Triple(7L, null, 1L)), backend.fetchConversationCalls)
            val loaded = controller.uiState.value as OverlayUiState.Completed
            assertFalse(loaded.isLoadingDetails)
            assertEquals(71L, loaded.turnId)
            assertEquals("When does the next train leave?", loaded.promptText)
            assertEquals("The next train leaves at **08:52**.", loaded.answerMarkdown)
            assertEquals(listOf(note), loaded.statusNotes)
        }
    }

    @Test
    fun onSelectPickedConversationUsesCachedTurnImmediatelyWithoutFetch() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val cachedTurn = sampleTurn(
            id = 82L,
            conversationId = 8L,
            request = "Cached prompt",
            answer = "Full cached **answer**",
        )
        backend.cachedConversations[8L] = LoadedTurns(turns = listOf(cachedTurn))
        val speech = FakeSpeechController()
        val picked = PickerConversation(
            conversationId = 8L,
            latestTurnId = 82L,
            title = "Cached thread",
            subtitle = "Short preview",
            ageOrElapsed = "5m",
            status = TurnStatus.COMPLETED,
            isActive = false,
            requestPreview = "Short prompt",
            answerPreview = "Short preview",
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            controller.onSelectPickedConversation(picked)

            val completed = controller.uiState.value as OverlayUiState.Completed
            assertFalse(completed.isLoadingDetails)
            assertEquals(82L, completed.turnId)
            assertEquals("Cached prompt", completed.promptText)
            assertEquals("Full cached **answer**", completed.answerMarkdown)

            advanceUntilIdle()
            assertTrue(backend.fetchConversationCalls.isEmpty())
        }
    }

    @Test
    fun widgetsReachTheCardOfALiveAndOfAStoredAnswer() = runTest {
        val widgets = listOf(WidgetSpec(id = "trains", kind = "transit_board", title = "Trains"))
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.cachedConversations[8L] = LoadedTurns(
            turns = listOf(sampleTurn(id = 82L, conversationId = 8L, answer = "", widgets = widgets)),
        )
        backend.fetchConversationResults[8L] = Result.success(
            LoadedTurns(turns = listOf(sampleTurn(id = 83L, conversationId = 8L, answer = "", widgets = widgets + widgets))),
        )
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            controller.onSubmitTyped("trains")
            val live = ActiveTurnSnapshot(turnId = 42L, conversationId = 7L, promptText = "trains", widgets = widgets)
            backend.activeTurnFlow.value = live
            advanceUntilIdle()
            assertEquals(widgets, (controller.uiState.value as OverlayUiState.Streaming).widgets)

            backend.activeTurnFlow.value = live.copy(isStreaming = false, isCompleted = true)
            advanceUntilIdle()
            assertEquals(widgets, (controller.uiState.value as OverlayUiState.Completed).widgets)

            controller.onSelectPickedConversation(
                PickerConversation(
                    conversationId = 8L,
                    latestTurnId = 83L,
                    title = "Trains",
                    subtitle = "",
                    ageOrElapsed = "5m",
                    status = TurnStatus.COMPLETED,
                    isActive = false,
                ),
            )
            assertEquals(widgets, (controller.uiState.value as OverlayUiState.Completed).widgets)
            advanceUntilIdle()
            assertEquals(widgets + widgets, (controller.uiState.value as OverlayUiState.Completed).widgets)
        }
    }

    @Test
    fun onSelectPickedActiveThreadAttachesAndClearsOnHideUnlessFollowUpStarted() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = CONNECTED
        val speech = FakeSpeechController()
        val runningItem = PickerConversation(
            conversationId = 202L,
            latestTurnId = 2021L,
            title = "Kitchen quotes",
            subtitle = "Reading quote-2.pdf",
            ageOrElapsed = "47s",
            status = TurnStatus.RUNNING,
            isActive = true,
            requestPreview = "Compare the three quotes",
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            controller.onSelectPickedConversation(runningItem)

            assertEquals(listOf(202L), backend.attachCalls)
            val initial = controller.uiState.value as OverlayUiState.Streaming
            assertEquals(202L, initial.conversationId)
            assertEquals(2021L, initial.turnId)
            assertEquals("Compare the three quotes", initial.promptText)
            assertEquals("Reading quote-2.pdf", initial.progressStatus)

            // Placeholder emitted by attachToConversation before ThreadSnapshot must not blank the prompt.
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                conversationId = 202L,
                promptText = "",
                isStreaming = true,
            )
            advanceUntilIdle()
            val placeholder = controller.uiState.value as OverlayUiState.Streaming
            assertEquals("Compare the three quotes", placeholder.promptText)
            assertEquals(2021L, placeholder.turnId)

            // Live ThreadSnapshot arrives.
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 2021L,
                conversationId = 202L,
                promptText = "Compare the three quotes",
                streamedMarkdown = "Quote 1 misses installation.",
                isStreaming = true,
            )
            advanceUntilIdle()

            // Dismissing after only viewing clears activeTurn so the next power-button hold starts fresh.
            controller.onSessionHidden()
            assertEquals(1, backend.clearActiveTurnCalls)
            assertNull(backend.activeTurnFlow.value)
            assertTrue(controller.uiState.value is OverlayUiState.Listening)

            // Re-open, pick the running thread, and send a follow-up -> hide must keep the follow-up alive.
            controller.onSessionShown()
            advanceUntilIdle()
            controller.onSelectPickedConversation(runningItem)
            controller.onSubmitTyped("Check warranty terms too")
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 2022L,
                conversationId = 202L,
                promptText = "Check warranty terms too",
                isStreaming = true,
            )
            advanceUntilIdle()

            controller.onSessionHidden()
            assertEquals(1, backend.clearActiveTurnCalls)
            assertTrue(backend.activeTurnFlow.value?.isLive == true)
            assertFalse(controller.isViewingActiveTurn.value)
            assertTrue(controller.uiState.value is OverlayUiState.Listening)
        }
    }

    @Test
    fun onSelectPickedQueuedThreadFetchesTurnWithoutAttaching() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.fetchTurnResults[2031L] = Result.success(
            sampleTurn(
                id = 2031L,
                conversationId = 203L,
                status = TurnStatus.QUEUED,
                request = "Back up the photos to NAS",
                answer = "",
            ),
        )
        val speech = FakeSpeechController()
        val queuedItem = PickerConversation(
            conversationId = 203L,
            latestTurnId = 2031L,
            title = "Back up the photos",
            subtitle = "Queued",
            ageOrElapsed = "3s",
            status = TurnStatus.QUEUED,
            isActive = true,
            requestPreview = "Back up the photos",
        )
        withController(this, backend, speech, hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()

            controller.onSelectPickedConversation(queuedItem)
            assertTrue(backend.attachCalls.isEmpty())
            val loading = controller.uiState.value as OverlayUiState.Completed
            assertTrue(loading.isLoadingDetails)

            advanceUntilIdle()
            assertEquals(listOf(2031L), backend.fetchTurnCalls)
            assertTrue(backend.attachCalls.isEmpty())
            val loaded = controller.uiState.value as OverlayUiState.Completed
            assertFalse(loaded.isLoadingDetails)
            assertEquals("Back up the photos to NAS", loaded.promptText)
            assertEquals("Queued — waiting for a slot…", loaded.answerMarkdown)
        }
    }

    @Test
    fun aPickedQueuedTurnThatHasEndedMeanwhileIsNotCalledQueued() = runTest {
        val widgets = listOf(WidgetSpec(id = "trains", kind = "transit_board", title = "Trains"))
        val backend = FakeBackend(initialEnrollment = enrolledState())
        withController(this, backend, FakeSpeechController(), hasPermission = true) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            fun pickedWhen(turn: TurnRecord): OverlayUiState.Completed {
                backend.fetchTurnResults[turn.id] = Result.success(turn)
                controller.onSelectPickedConversation(
                    PickerConversation(
                        conversationId = turn.conversationId,
                        latestTurnId = turn.id,
                        title = "Trains",
                        subtitle = "Queued",
                        ageOrElapsed = "3s",
                        status = TurnStatus.QUEUED,
                        isActive = true,
                    ),
                )
                advanceUntilIdle()
                return controller.uiState.value as OverlayUiState.Completed
            }

            val ended = pickedWhen(sampleTurn(id = 91L, conversationId = 9L, answer = "", widgets = widgets))
            assertEquals("", ended.answerMarkdown)
            assertEquals(widgets, ended.widgets)

            val started = pickedWhen(
                sampleTurn(id = 92L, conversationId = 9L, status = TurnStatus.RUNNING, answer = ""),
            )
            assertEquals("Queued — waiting for a slot…", started.answerMarkdown)
        }
    }

    @Test
    fun onQuickOpenConversationsCancelsSttAndPlaysPickerSelect() = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        val speech = FakeSpeechController()
        val haptics = RecordingHapticsPlayer()
        withController(this, backend, speech, hasPermission = true, haptics = haptics) { controller ->
            controller.onSessionShown()
            advanceUntilIdle()
            haptics.played.clear()

            controller.onQuickOpenConversations()

            assertEquals(1, speech.cancelListeningCalls)
            assertEquals(listOf(HapticCue.PICKER_SELECT), haptics.played)
        }
    }

    private fun sampleActiveThread(
        id: Long,
        conversationId: Long,
        status: TurnStatus,
        title: String,
        request: String = title,
        elapsedSecs: Long = 30L,
        latestStatus: String? = null,
    ) = HistoryActiveThread(
        id = id,
        conversationId = conversationId,
        lane = Lane.THREAD,
        status = status,
        createdAtMs = 0L,
        elapsedSecs = elapsedSecs,
        title = title,
        request = request,
        origin = TurnOrigin.TYPED,
        latestStatus = latestStatus,
    )

    private fun sampleHistoryItem(
        id: Long,
        conversationId: Long,
        title: String,
        requestPreview: String = title,
        answerPreview: String = "",
        relativeTime: String = "5 minutes ago",
    ) = HistoryItem(
        id = id,
        conversationId = conversationId,
        turnCount = 1L,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        origin = TurnOrigin.TYPED,
        createdAtMs = 0L,
        createdLocal = "2026-01-01 12:00",
        createdDate = "2026-01-01",
        relativeTime = relativeTime,
        title = title,
        requestPreview = requestPreview,
        answerPreview = answerPreview,
        widgetCount = 0L,
        hasAnswer = answerPreview.isNotBlank(),
    )

    private fun sampleTurn(
        id: Long,
        conversationId: Long,
        status: TurnStatus = TurnStatus.COMPLETED,
        request: String = "Prompt $id",
        answer: String = "Answer $id",
        statusNotes: List<StatusNote> = emptyList(),
        widgets: List<WidgetSpec> = emptyList(),
    ) = TurnRecord(
        id = id,
        lane = Lane.THREAD,
        status = status,
        conversationId = conversationId,
        createdAtMs = id,
        request = request,
        answer = answer,
        statusNotes = statusNotes,
        widgets = widgets,
    )

    private val plan = WidgetSpec(
        id = "plan",
        kind = "day_plan",
        title = "Plan",
        view = Json.parseToJsonElement(
            """{"title":"Plan","state":"active","children":[
                {"type":"item","name":"task.0","title":"Water the plants","checked":false}]}""",
        ),
    )

    /** An answer with a card on which something was ticked. */
    private fun withTickedPlan(
        isCardStarting: () -> Boolean = { false },
        test: suspend TestScope.(AssistantOverlayController, FakeBackend, FakeSpeechController, waiting: () -> List<String>) -> Unit,
    ) = runTest {
        val backend = FakeBackend(initialEnrollment = enrolledState())
        backend.connectionFlow.value = CONNECTED
        val speech = FakeSpeechController()
        val inputs = CardInputs()
        withController(this, backend, speech, hasPermission = true, cardInputs = inputs, isCardStarting = isCardStarting) { controller ->
            backend.activeTurnFlow.value = ActiveTurnSnapshot(
                turnId = 5L,
                conversationId = 3L,
                promptText = "Plan my day",
                widgets = listOf(plan),
                isStreaming = false,
                isCompleted = true,
            )
            controller.onSessionShown(showCompletedTurn = true)
            advanceUntilIdle()
            val card = Card.of(plan.view)!!
            inputs.set(CardKey(5L, "plan"), card, card.children.single() as CardNode.Control, InputValue.Tick(true))
            test(controller, backend, speech) {
                CardChanges(inputs, listOfNotNull(controller.answerWithCards(controller.uiState.value))).waiting("").map { it.line }
            }
        }
    }

    private val planTicked = "\n\nChanges on the card:\n✓ Water the plants"

    @Test
    fun aTypedFollowUpTellsWhatWasTicked() = withTickedPlan { controller, backend, _, waiting ->
        assertEquals(listOf("✓ Water the plants"), waiting())
        controller.onSubmitTyped("Fine ")
        assertEquals("Fine$planTicked", backend.askCalls.single().text)
        assertEquals("Fine$planTicked", (controller.uiState.value as OverlayUiState.Streaming).promptText)
        assertEquals(emptyList<String>(), waiting())
    }

    @Test
    fun aSpokenFollowUpShowsWhatWasTickedAndTellsIt() = withTickedPlan { controller, backend, speech, waiting ->
        controller.onStartFollowUpVoice(5L, 3L)
        advanceUntilIdle()
        assertTrue(controller.uiState.value is OverlayUiState.Listening)
        assertEquals("while it listens", listOf("✓ Water the plants"), waiting())
        controller.onTapToEdit()
        assertEquals("while it is edited", listOf("✓ Water the plants"), waiting())
        controller.onStartVoiceFromEditing()
        advanceUntilIdle()
        speech.emit(SpeechEvent.FinalResult("Fine"))
        assertEquals("Fine$planTicked", backend.askCalls.single().text)
        assertEquals(InputSource.VOICE, backend.askCalls.single().source)
    }

    @Test
    fun anotherConversationHearsNothingOfTheCard() = withTickedPlan { controller, backend, speech, waiting ->
        controller.onStartNewVoice()
        advanceUntilIdle()
        assertEquals(emptyList<String>(), waiting())
        speech.emit(SpeechEvent.FinalResult("Any news"))
        assertEquals("Any news", backend.askCalls.single().text)
    }

    @Test
    fun aPromptOfACardSaysAllByItself() = withTickedPlan { controller, backend, _, waiting ->
        controller.onCardPrompt("Draft a reply")
        assertEquals("Draft a reply", backend.askCalls.single().text)
        backend.lastOnSettled(true)
        controller.onSwitchToTyping()
        assertEquals("not told by it", listOf("✓ Water the plants"), waiting())
    }

    @Test
    fun aLostNudgeHasToldNothing() = withTickedPlan { controller, backend, _, waiting ->
        val running = ActiveTurnSnapshot(turnId = 5L, conversationId = 3L, promptText = "Plan my day", widgets = listOf(plan))
        backend.activeTurnFlow.value = running
        advanceUntilIdle()
        controller.onSubmitTyped("Hurry")
        assertTrue(backend.askCalls.single().isNudge)
        controller.onSwitchToTyping()
        assertEquals("on its way", emptyList<String>(), waiting())
        backend.lastOnSettled(false)
        assertEquals(listOf("✓ Water the plants"), waiting())
    }

    @Test
    fun aCardThatIsDoneByNowSaysNothingWhileAFollowUpIsSpoken() = withTickedPlan { controller, backend, speech, waiting ->
        controller.onStartFollowUpVoice(5L, 3L)
        advanceUntilIdle()
        val read = mutableSetOf<Any>()
        Snapshot.observe(readObserver = read::add) { controller.answerWithCards(controller.uiState.value) }
        var isNoticed = false
        Snapshot.sendApplyNotifications()
        val observer = Snapshot.registerApplyObserver { changed, _ -> if (changed.any(read::contains)) isNoticed = true }
        val done = plan.copy(view = Json.parseToJsonElement("""{"title":"Plan","state":"done","children":[]}"""))
        backend.changedCardsFlow.emit(listOf(TurnWidget(5L, done)))
        advanceUntilIdle()
        assertEquals(emptyList<String>(), waiting())
        Snapshot.sendApplyNotifications()
        observer.dispose()
        assertTrue("the input bar is drawn again", isNoticed)
        speech.emit(SpeechEvent.FinalResult("Fine"))
        assertEquals("Fine", backend.askCalls.single().text)
    }

    @Test
    fun nothingRepliesWhileACardIsStartingATurn() {
        var isStarting = true
        withTickedPlan(isCardStarting = { isStarting }) { controller, backend, speech, waiting ->
            controller.onSubmitTyped("Fine")
            controller.onCardPrompt("Draft a reply")
            assertTrue("the answer stays", controller.uiState.value is OverlayUiState.Completed)
            controller.onStartFollowUpVoice(5L, 3L)
            advanceUntilIdle()
            speech.emit(SpeechEvent.FinalResult("Fine"))
            assertEquals(OverlayUiState.Editing("Fine", 3L, 5L), controller.uiState.value)
            controller.onSubmitTyped("Fine")
            assertEquals("still written there", OverlayUiState.Editing("Fine", 3L, 5L), controller.uiState.value)
            assertEquals(emptyList<AskCall>(), backend.askCalls)
            assertEquals("nothing is told by it", listOf("✓ Water the plants"), waiting())
            isStarting = false
            controller.onSubmitTyped("Fine")
            assertEquals("Fine$planTicked", backend.askCalls.single().text)
        }
    }

    @Test
    fun aNewConversationDoesNotWaitForACard() = withTickedPlan(isCardStarting = { true }) { controller, backend, speech, _ ->
        controller.onStartNewVoice()
        advanceUntilIdle()
        speech.emit(SpeechEvent.FinalResult("Any news"))
        assertEquals("Any news", backend.askCalls.single().text)
    }

    @Test
    fun whatWasBeingWrittenIsStillThereWhenACardStartsATurn() = withTickedPlan { controller, backend, _, _ ->
        controller.onStartFollowUpVoice(5L, 3L)
        advanceUntilIdle()
        controller.onTapToEdit()
        controller.onDraftChanged("And then")
        val started = ActiveTurnSnapshot(turnId = 6L, conversationId = 3L, promptText = "Activate plan", startedBy = CardKey(5L, "plan"))
        backend.activeTurnFlow.value = started
        advanceUntilIdle()
        backend.activeTurnFlow.value = started.copy(streamedMarkdown = "Done")
        advanceUntilIdle()
        assertEquals("And then", (controller.uiState.value as OverlayUiState.Streaming).draft)
    }

    @Test
    fun aRetryTellsWhatTheLostMessageDidNot() = withTickedPlan { controller, backend, _, waiting ->
        controller.onSubmitTyped("Fine")
        backend.lastOnSettled(false)
        backend.activeTurnFlow.value =
            ActiveTurnSnapshot(promptText = "Fine$planTicked", isStreaming = false, errorMessage = "No connection")
        advanceUntilIdle()
        assertTrue(controller.uiState.value is OverlayUiState.Error)
        assertEquals("not told yet", listOf("✓ Water the plants"), waiting())
        controller.onRetry()
        assertEquals("not twice", "Fine$planTicked", backend.askCalls.last().text)
        assertEquals(2, backend.askCalls.size)
        controller.onSwitchToTyping()
        assertEquals("told by now", emptyList<String>(), waiting())
    }

    @Test
    fun aNudgeTellsTooButNotAnAnswer() = withTickedPlan { controller, backend, _, waiting ->
        val running = ActiveTurnSnapshot(turnId = 5L, conversationId = 3L, promptText = "Plan my day", widgets = listOf(plan))
        backend.activeTurnFlow.value = running.copy(pendingQuestion = PendingQuestion("Which day?", QuestionKind.YES_NO, askedAtMs = 1L))
        advanceUntilIdle()
        assertEquals("an answer is no message", emptyList<String>(), waiting())
        controller.onAnswerQuestion("Today")
        advanceUntilIdle()
        assertEquals(listOf(3L to "Today"), backend.answerCalls)
        backend.activeTurnFlow.value = running
        advanceUntilIdle()
        assertEquals("not told by it", listOf("✓ Water the plants"), waiting())
        controller.onSubmitTyped("Hurry")
        assertEquals("Hurry$planTicked", backend.askCalls.single().text)
        assertTrue(backend.askCalls.single().isNudge)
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
        val isNudge: Boolean = false,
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
        val cachedHistoryFeedFlow = MutableStateFlow<Reply.HistoryFeed?>(null)

        val changedCardsFlow = MutableSharedFlow<List<TurnWidget>>()
        override val changedCards: SharedFlow<List<TurnWidget>> = changedCardsFlow

        val cachedConversations = mutableMapOf<Long, LoadedTurns>()
        var historyFeedResult: Result<Reply.HistoryFeed> = Result.success(
            Reply.HistoryFeed(nowMs = 0L, items = emptyList(), activeThreads = emptyList()),
        )
        val historyFeedLimits = mutableListOf<Long>()
        val attachCalls = mutableListOf<Long>()
        var clearActiveTurnCalls: Int = 0
        val fetchConversationCalls = mutableListOf<Triple<Long, Long?, Long>>()
        val fetchConversationResults = mutableMapOf<Long, Result<LoadedTurns>>()
        val fetchTurnCalls = mutableListOf<Long>()
        val fetchTurnResults = mutableMapOf<Long, Result<TurnRecord?>>()

        val askCalls = mutableListOf<AskCall>()
        val answerCalls = mutableListOf<Pair<Long, String>>()
        val cancelCalls = mutableListOf<Long>()
        val seenTurns = mutableListOf<Long>()

        override fun markSeen(conversationId: Long?, turnId: Long) {
            seenTurns += turnId
        }

        override val enrollmentState: StateFlow<EnrollmentState> = enrollmentFlow
        override val connectionState: StateFlow<WsConnectionState> = connectionFlow
        override val activeTurn: StateFlow<ActiveTurnSnapshot?> = activeTurnFlow
        override val cachedHistoryFeed: StateFlow<Reply.HistoryFeed?> = cachedHistoryFeedFlow

        var lastOnSettled: (Boolean) -> Unit = {}

        override fun cachedConversation(conversationId: Long): LoadedTurns? =
            cachedConversations[conversationId]

        override fun startAsk(
            text: String,
            source: InputSource,
            replyToTurnId: Long?,
            forceNew: Boolean,
            isNudge: Boolean,
            onSettled: (isAccepted: Boolean) -> Unit,
        ) {
            askCalls += AskCall(text, source, replyToTurnId, forceNew, isNudge)
            lastOnSettled = onSettled
        }

        override fun attachToConversation(conversationId: Long) {
            attachCalls += conversationId
        }

        var answerResult: Result<Unit> = Result.success(Unit)
        var beforeAnswer: suspend () -> Unit = {}

        override suspend fun answerQuestion(conversationId: Long, answer: String): Result<Unit> {
            answerCalls += conversationId to answer
            beforeAnswer()
            return answerResult
        }

        override suspend fun cancelTurn(turnId: Long): Result<Unit> {
            cancelCalls += turnId
            return Result.success(Unit)
        }

        override fun clearActiveTurn() {
            clearActiveTurnCalls++
            activeTurnFlow.value = null
        }

        override suspend fun fetchHistoryFeed(limit: Long, query: String?): Result<Reply.HistoryFeed> {
            historyFeedLimits += limit
            return historyFeedResult.onSuccess {
                if (query.isNullOrBlank()) {
                    cachedHistoryFeedFlow.value = it
                }
            }
        }

        override suspend fun fetchConversation(
            conversationId: Long,
            before: Long?,
            limit: Long,
        ): Result<LoadedTurns> {
            fetchConversationCalls += Triple(conversationId, before, limit)
            val result = fetchConversationResults[conversationId] ?: Result.success(LoadedTurns())
            if (before == null) {
                result.onSuccess { loaded ->
                    if (loaded.turns.isNotEmpty()) {
                        cachedConversations[conversationId] = loaded
                    }
                }
            }
            return result
        }

        override suspend fun fetchTurn(turnId: Long): Result<TurnRecord?> {
            fetchTurnCalls += turnId
            return fetchTurnResults[turnId] ?: Result.success(null)
        }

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

    private companion object {
        val CARD_TURN = ActiveTurnSnapshot(
            turnId = 12L,
            conversationId = 11L,
            promptText = "Activate plan",
            startedBy = CardKey(11L, "plan"),
        )

        val CONNECTED = WsConnectionState.Connected(deviceId = "phone", role = null)
    }
}
