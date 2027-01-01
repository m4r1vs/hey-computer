package io.github.m4r1vs.heycomputer.wear.data

import io.github.m4r1vs.heycomputer.wire.FailReason
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WearTurnSnapshotTest {
    private val ended = WearTurnSnapshot(turnId = 58L, promptText = "Next train?", isStreaming = false)

    @Test
    fun anAnswerOnTheScreenIsSeen() {
        assertEquals(58L, ended.copy(isCompleted = true, streamedText = "At 08:52.").seenTurnId)
        assertEquals(58L, ended.copy(failReason = FailReason.TIMEOUT).seenTurnId)
    }

    @Test
    fun whatIsNotOnTheScreenIsNotSeen() {
        assertNull("still written", ended.copy(isStreaming = true, streamedText = "At").seenTurnId)
        assertNull(
            "only offered to the phone",
            ended.copy(isCompleted = true, streamedText = "| Train | Leaves |\n| --- | --- |\n| RE 1 | 09:12 |").seenTurnId,
        )
        assertNull("only the view was lost", ended.copy(errorMessage = "Live connection ended.").seenTurnId)
        assertNull("never got a number", ended.copy(turnId = null, isCompleted = true, streamedText = "At 08:52.").seenTurnId)
    }

    @Test
    fun stoppedIsNoFailure() {
        assertTrue(ended.copy(failReason = FailReason.CANCELLED).isStopped)
        assertFalse(ended.copy(failReason = FailReason.TIMEOUT).isStopped)
    }
}
