package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.TurnOrigin
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WaitingMessagesTest {
    private val waiting = WaitingMessages()

    @Test
    fun aMessageKeepsItsRowWhenTheServerHasIt() {
        val own = waiting.add("And back?", InputSource.VOICE)
        // The feed is from before the server had it.
        assertFalse(waiting.see(emptyList()))
        assertEquals(listOf(own), waiting.all)

        waiting.accepted(own, turnId = 9L)
        assertFalse(waiting.see(listOf(queued(9L, "And back?"), queued(10L, "From another phone"))))
        assertEquals(listOf(own.key, "turn_10"), waiting.all.map { it.key })
        assertEquals(listOf(InputSource.VOICE, InputSource.TYPED), waiting.all.map { it.source })
    }

    @Test
    fun theFeedCanBeFasterThanTheReply() {
        val own = waiting.add("And back?", InputSource.TYPED)
        waiting.see(listOf(queued(9L, "And back?")))
        waiting.accepted(own, turnId = 9L)
        assertEquals(listOf(9L), waiting.all.map { it.turnId })
    }

    @Test
    fun whatWaitsNoLongerIsToBeReadInTheConversation() {
        waiting.see(listOf(queued(9L, "One"), queued(10L, "Two")))
        assertTrue(waiting.see(listOf(queued(10L, "Two"))))
        assertEquals(listOf("Two"), waiting.all.map { it.text })

        // Not if it was taken back here.
        waiting.remove(waiting.all.single())
        assertFalse(waiting.see(emptyList()))
    }

    private fun queued(id: Long, text: String) = HistoryActiveThread(
        id = id,
        conversationId = 5L,
        lane = Lane.THREAD,
        status = TurnStatus.QUEUED,
        createdAtMs = 0L,
        elapsedSecs = 1L,
        title = text,
        request = text,
        origin = TurnOrigin.TYPED,
    )
}
