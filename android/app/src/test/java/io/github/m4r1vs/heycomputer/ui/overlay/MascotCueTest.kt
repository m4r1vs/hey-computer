package io.github.m4r1vs.heycomputer.ui.overlay

import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.ui.components.Mood
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MascotCueTest {
    private val question = PendingQuestion(question = "Shall I?", kind = QuestionKind.YES_NO, askedAtMs = 1L)
    private val thinking = OverlayUiState.Streaming(promptText = "Hi")
    private val asking = thinking.copy(pendingQuestion = question)
    private val submitting = asking.copy(isSubmittingAnswer = true)
    private val answered = OverlayUiState.Completed(1L, 1L, "Hi", "Hello")

    @Test
    fun looksAtWhatMatters() {
        assertEquals(LooksAt.CARET, OverlayUiState.Editing().mascotCue.looksAt)
        assertEquals(LooksAt.YOU, OverlayUiState.Listening().mascotCue.looksAt)
        assertEquals(LooksAt.TEXT, answered.mascotCue.looksAt)
    }

    @Test
    fun isInTheWaveForAsLongAsThereIsOne() {
        val states = listOf(thinking, asking, submitting, thinking.copy(streamedMarkdown = "Hel"), asking.copy(isCancelling = true))
        for (state in states) assertTrue(state.isInTheWave)
        for (state in listOf(answered, OverlayUiState.Editing(), OverlayUiState.Error("Network error", "Offline"))) {
            assertFalse(state.isInTheWave)
        }
    }

    @Test
    fun isRuefulForEveryKindOfFailure() {
        val failures = listOf(
            OverlayUiState.Error("Network error", "Offline"),
            OverlayUiState.Error("Device revoked", "Enroll again", isRevoked = true),
            OverlayUiState.LocalActionConfirmed("Timer", "Couldn’t", isError = true),
            answered.copy(errorDetail = "Failed"),
        )
        for (failure in failures) {
            assertEquals(Mood.RUEFUL, failure.mascotCue.mood)
            assertNull(reactionTo(failure, before = thinking))
        }
    }

    @Test
    fun watchesOverAnAnswerThatItWorkedOn() {
        assertTrue(answered.hasMascot(before = thinking))
        // Out of the picker, or with more of the same answer.
        assertFalse(answered.hasMascot(before = null))
        assertFalse(answered.hasMascot(before = answered.copy(isLoadingDetails = true)))
        assertTrue(answered.copy(errorDetail = "Failed").hasMascot(before = null))
    }

    @Test
    fun reactsOnceToWhatIsNew() {
        assertNull(reactionTo(thinking, before = null))
        // It leaps then, which says enough.
        assertNull(reactionTo(thinking, before = OverlayUiState.Editing("Hi")))
        assertNull(reactionTo(asking, before = thinking))
        assertEquals(MascotReaction.NOD, reactionTo(answered, before = thinking))
        assertNull(reactionTo(answered, before = answered.copy(isLoadingDetails = true)))
    }

    @Test
    fun isNudgedByAnotherRequestWhileItWorks() {
        val working = thinking.copy(turnId = 7L, promptText = "Plan my ride")
        val nudged = OverlayUiState.Streaming(promptText = "By bike, please")
        assertEquals(MascotReaction.NUDGED, reactionTo(nudged, before = working))
        assertEquals(MascotReaction.NUDGED, reactionTo(nudged, before = working.copy(streamedMarkdown = "Leave")))
        // Then the server takes it, and it can be nudged again.
        val accepted = nudged.copy(turnId = 8L)
        assertNull(reactionTo(accepted, before = nudged))
        assertEquals(MascotReaction.NUDGED, reactionTo(nudged.copy(promptText = "By train"), before = accepted))
        // The server can be quicker than the next frame.
        val here = working.copy(conversationId = 3L)
        assertEquals(MascotReaction.NUDGED, reactionTo(accepted.copy(conversationId = 3L), before = here))
        assertNull(reactionTo(accepted.copy(conversationId = 4L), before = here))
        // The first request of all was not in the middle of anything.
        assertNull(reactionTo(working, before = working.copy(turnId = null)))
    }

    @Test
    fun watchesTheCaretOfWhatIsWrittenBelowAnAnswer() {
        assertEquals(LooksAt.CARET, answered.mascotCue(isWriting = true).looksAt)
        assertEquals(answered.mascotCue, answered.mascotCue(isWriting = false))
        for (state in listOf(thinking, answered.copy(errorDetail = "Failed"), OverlayUiState.Error("Network error", "Offline"))) {
            assertEquals(state.mascotCue, state.mascotCue(isWriting = true))
        }
    }

    @Test
    fun isHappyAboutAFinishedLocalActionOnly() {
        val done = OverlayUiState.LocalActionConfirmed("Timer", "10-minute timer set")
        assertEquals(MascotReaction.CHEER, reactionTo(done, before = OverlayUiState.Listening()))
        assertNull(reactionTo(done, before = done))
        assertNull(reactionTo(done.copy(isError = true), before = OverlayUiState.Listening()))
    }
}
