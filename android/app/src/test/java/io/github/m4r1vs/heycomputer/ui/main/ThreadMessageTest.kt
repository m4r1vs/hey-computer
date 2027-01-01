package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.NO_CONNECTION
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import org.junit.Assert.assertEquals
import org.junit.Test

class ThreadMessageTest {
    private val running = ActiveTurnSnapshot(turnId = 9L, conversationId = 5L, promptText = "plan a trip")

    private fun message(
        live: ActiveTurnSnapshot?,
        isCancelling: Boolean = false,
        isConnected: Boolean = true,
        isCardStarting: Boolean = false,
        last: Long = 8L,
    ) = threadMessage(live, isCancelling, isConnected, isCardStarting, last)

    @Test
    fun aMessageWaitsForTheRunningTurn() = assertEquals(ThreadMessage.Queue(9L), message(running))

    @Test
    fun alsoBehindTheFirstTurnOfAConversation() =
        assertEquals(ThreadMessage.Queue(9L), message(running.copy(conversationId = null), last = 5L))

    @Test
    fun nothingGoesBeforeTheServerKnowsTheTurnOrWhileItEnds() {
        assertEquals(ThreadMessage.NotYet(), message(running.copy(turnId = null)))
        assertEquals(ThreadMessage.NotYet(), message(running, isCancelling = true))
    }

    @Test
    fun aFollowUpStaysInTheBarWhileThereIsNoConnectionButAnOrdinaryMessageWaitsForIt() {
        assertEquals(ThreadMessage.NotYet(NO_CONNECTION), message(running, isConnected = false))
        assertEquals(ThreadMessage.Ask(8L), message(null, isConnected = false))
    }

    @Test
    fun aMessageDoesNotRunIntoTheTurnThatACardIsStarting() {
        assertEquals(ThreadMessage.NotYet(), message(null, isCardStarting = true))
        assertEquals("the turn is there", ThreadMessage.Queue(9L), message(running, isCardStarting = true))
    }

    @Test
    fun whatIsWrittenAnswersTheOpenQuestion() {
        val asking = running.copy(pendingQuestion = PendingQuestion("Now?", QuestionKind.YES_NO, 1L))
        assertEquals(ThreadMessage.Answer, message(asking))
        assertEquals(ThreadMessage.NotYet(NO_CONNECTION), message(asking, isConnected = false))
        // The live view broke off, but the question is still there.
        assertEquals(ThreadMessage.Answer, message(asking.copy(isStreaming = false, errorMessage = "ended")))
    }

    @Test
    fun afterATurnTheNextOneFollows() {
        assertEquals(ThreadMessage.Ask(8L), message(running.copy(isStreaming = false, isCompleted = true)))
        assertEquals(ThreadMessage.Ask(8L), message(null))
    }
}
