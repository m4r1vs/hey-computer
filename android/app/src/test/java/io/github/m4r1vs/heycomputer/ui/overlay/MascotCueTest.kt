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
        assertEquals(LooksAt.WAVE, thinking.mascotCue.looksAt)
        assertEquals(LooksAt.TEXT, thinking.copy(streamedMarkdown = "Hel").mascotCue.looksAt)
        assertEquals(LooksAt.TEXT, answered.mascotCue.looksAt)
    }

    @Test
    fun aQuestionComesBeforeWhatIsAlreadyWritten() {
        val cue = asking.copy(streamedMarkdown = "So far").mascotCue
        assertEquals(MascotCue(Mood.ASKING, LooksAt.YOU, Stance.UP), cue)
        assertEquals(LooksAt.WAVE, submitting.mascotCue.looksAt)
        assertEquals(LooksAt.YOU, asking.copy(isCancelling = true).mascotCue.looksAt)
        assertEquals(Mood.CALM, asking.copy(isCancelling = true).mascotCue.mood)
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
            assertEquals(Stance.UP, failure.mascotCue.stance)
            assertNull(reactionTo(failure, before = thinking))
        }
    }

    @Test
    fun leavesTheStageToAnAnswer() {
        assertEquals(Stance.LEAVING, answered.mascotCue.stance)
        assertTrue(staysFor(answered.mascotCue, before = thinking))
        // Out of the picker, or with more of the same answer.
        assertFalse(staysFor(answered.mascotCue, before = null))
        assertFalse(staysFor(answered.mascotCue, before = answered.copy(isLoadingDetails = true)))
        assertTrue(staysFor(answered.copy(errorDetail = "Failed").mascotCue, before = null))
    }

    @Test
    fun reactsOnceToWhatIsNew() {
        assertNull(reactionTo(thinking, before = null))
        assertEquals(MascotReaction.NOD, reactionTo(thinking, before = OverlayUiState.Editing("Hi")))
        assertEquals(MascotReaction.NOD, reactionTo(thinking, before = answered))
        assertNull(reactionTo(thinking.copy(progressStatus = "Reading"), before = thinking))
        assertEquals(MascotReaction.PERK_UP, reactionTo(asking, before = thinking))
        assertNull(reactionTo(asking, before = asking))
        assertEquals(MascotReaction.NOD, reactionTo(submitting, before = asking))
        assertNull(reactionTo(thinking, before = submitting))
        assertEquals(MascotReaction.SORRY, reactionTo(asking.copy(answerError = "Offline"), before = submitting))
        assertNull(reactionTo(asking.copy(isCancelling = true), before = asking))
        assertEquals(MascotReaction.NOD, reactionTo(answered, before = thinking))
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
        assertEquals(MascotReaction.NOD, reactionTo(nudged, before = OverlayUiState.Editing("Hi")))
    }

    @Test
    fun watchesTheCaretWhileItIsBeingNudged() {
        assertEquals(LooksAt.CARET, thinking.mascotCue(isWriting = true).looksAt)
        assertEquals(LooksAt.CARET, thinking.copy(streamedMarkdown = "Hel").mascotCue(isWriting = true).looksAt)
        assertEquals(thinking.mascotCue, thinking.mascotCue(isWriting = false))
        // A question, a follow-up below an answer and an error have a cue of their own.
        for (state in listOf(asking, answered, OverlayUiState.Error("Network error", "Offline"))) {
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
