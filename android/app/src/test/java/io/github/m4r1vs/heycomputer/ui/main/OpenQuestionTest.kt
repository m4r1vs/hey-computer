package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class OpenQuestionTest {
    private val question = PendingQuestion("Which address?", QuestionKind.OPEN, askedAtMs = 1L)
    private val asking = ActiveTurnSnapshot(conversationId = 7L, promptText = "Plan it", pendingQuestion = question)

    @Test
    fun `a question can be answered also after the live view ended`() {
        assertEquals(question, asking.openQuestion)
        assertEquals(question, asking.copy(isStreaming = false, errorMessage = "The live view ended.").openQuestion)
    }

    @Test
    fun `a turn that is over asks nothing any more`() {
        assertNull(asking.copy(isStreaming = false, failReason = FailReason.CANCELLED).openQuestion)
        assertNull(asking.copy(isStreaming = false, isRevoked = true).openQuestion)
        assertNull(asking.copy(conversationId = null).openQuestion)
    }
}
