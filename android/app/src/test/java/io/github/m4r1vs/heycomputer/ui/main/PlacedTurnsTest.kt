package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.wire.InboxMessage
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import org.junit.Assert.assertEquals
import org.junit.Test

class PlacedTurnsTest {
    private fun turn(id: Long, answer: String = "Answer") = TurnRecord(
        id = id,
        lane = Lane.THREAD,
        status = TurnStatus.COMPLETED,
        conversationId = 1L,
        createdAtMs = 0L,
        request = "Question",
        answer = answer,
    )

    @Test
    fun whatTheAnswerTakesInStaysBelowIt() {
        val live = ActiveTurnSnapshot(
            turnId = 4L,
            conversationId = 1L,
            promptText = "Trains",
            takenIn = listOf(5L, 6L).map { InboxMessage(atMs = 0L, from = "user", text = "And back?", turnId = it) },
        )
        // The store tells of one already.
        val placed = placedTurns(listOf(turn(1L), turn(5L, "(addressed in turn #4)")), live)
        assertEquals(listOf(1L), placed.above.map { it.id })
        assertEquals(listOf(5L, 6L), placed.below.map { it.id })
        assertEquals("And back?", placed.below.last().request)

        assertEquals(listOf(1L, 5L), placedTurns(listOf(turn(1L), turn(5L)), null).above.map { it.id })
    }
}
