package io.github.m4r1vs.heycomputer.ui.components

import io.github.m4r1vs.heycomputer.ui.components.QuestionMove.ASK
import io.github.m4r1vs.heycomputer.ui.components.QuestionMove.CONFIRM
import io.github.m4r1vs.heycomputer.ui.components.QuestionMove.GIVE_BACK
import io.github.m4r1vs.heycomputer.ui.components.QuestionMove.LEAVE
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QuestionPlanTest {
    private val plan = QuestionPlan()
    private val first = question("Shall I move the meeting?")
    private val second = question("What should I tell the others?")

    @Test
    fun `an answer is confirmed only once the server took it`() {
        assertEquals(ASK, plan.see(first, isSubmitting = false))
        assertTrue(plan.send())
        assertNull(plan.see(first, isSubmitting = true))
        assertEquals(CONFIRM, plan.see(null, isSubmitting = false))
        assertEquals(LEAVE, plan.confirmed())
        assertNull(plan.shown)
    }

    @Test
    fun `an answer that is taken at once is confirmed although it was never seen on its way`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        assertEquals(CONFIRM, plan.see(null, isSubmitting = false))
    }

    @Test
    fun `a question that was answered elsewhere leaves without a confirmation`() {
        plan.see(first, isSubmitting = false)
        assertEquals(LEAVE, plan.see(null, isSubmitting = false))
    }

    @Test
    fun `an answer that came too late is not confirmed`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        plan.see(first, isSubmitting = true)
        assertEquals(LEAVE, plan.see(null, isSubmitting = false, isLost = true))

        plan.see(first, isSubmitting = false)
        assertTrue(plan.send())
        assertEquals(ASK, plan.see(second, isSubmitting = false, isLost = true))
        assertEquals(second, plan.shown)
    }

    @Test
    fun `a failed answer comes back, and can be sent again`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        plan.see(first, isSubmitting = true)
        assertNull(plan.giveBack())
        plan.see(first, isSubmitting = false)
        assertTrue(plan.isUnheard)
        assertEquals(GIVE_BACK, plan.giveBack())
        assertEquals(first, plan.shown)
        assertTrue(plan.send())
    }

    @Test
    fun `an answer that never left comes back`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        assertTrue(plan.isUnheard)
        assertEquals(GIVE_BACK, plan.giveBack())
    }

    @Test
    fun `the question may go a moment after the host stopped submitting`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        plan.see(first, isSubmitting = true)
        plan.see(first, isSubmitting = false)
        assertEquals(CONFIRM, plan.see(null, isSubmitting = false))
        assertFalse(plan.isUnheard)
    }

    @Test
    fun `the next question waits for the confirmation`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        assertEquals(CONFIRM, plan.see(second, isSubmitting = false))
        assertEquals(first, plan.shown)
        assertEquals(second, plan.next)
        assertEquals(ASK, plan.confirmed())
        assertEquals(second, plan.shown)
    }

    @Test
    fun `a next question that goes again during the confirmation is never asked`() {
        plan.see(first, isSubmitting = false)
        plan.send()
        plan.see(second, isSubmitting = false)
        plan.see(null, isSubmitting = false)
        assertEquals(LEAVE, plan.confirmed())
    }

    @Test
    fun `a question that replaces an open one is asked at once`() {
        plan.see(first, isSubmitting = false)
        assertEquals(ASK, plan.see(second, isSubmitting = false))
    }

    @Test
    fun `there is one answer, and none while the host sends one`() {
        plan.see(first, isSubmitting = true)
        assertFalse(plan.send())
        plan.see(first, isSubmitting = false)
        assertTrue(plan.send())
        assertFalse(plan.send())
    }

    @Test
    fun `a question that is there from the start is not asked again`() {
        val opened = QuestionPlan(first)
        assertNull(opened.see(first, isSubmitting = false))
        assertTrue(opened.send())
    }

    @Test
    fun `the same words asked again are a new question`() {
        plan.see(first, isSubmitting = false)
        assertEquals(ASK, plan.see(first.copy(askedAtMs = 2L), isSubmitting = false))
        assertNull(plan.see(first.copy(askedAtMs = 2L), isSubmitting = false))
    }

    @Test
    fun `answers come from the server, and until then from here`() {
        val listed = note("Is the usual station fine?", "yes")
        val open = note("Which address?", null)
        val own = note(first.question, "no")
        val step = StatusNote(0L, StatusNoteKind.STATUS, "Reading the calendar")
        assertEquals(listOf(step, listed, open, own), withAnswers(listOf(step, listed, open), listOf(own)))
        assertEquals(listOf(listed, own), withAnswers(listOf(listed, own), listOf(own)))
        assertEquals(listOf(step, own), withAnswers(listOf(note(first.question, null), step), listOf(own)))
    }

    @Test
    fun `answers are shown as they were tapped`() {
        assertEquals(SharedCopy.shared.turn.yes, answerLabel("yes"))
        assertEquals(SharedCopy.shared.turn.no, answerLabel(" No "))
        assertEquals("Tell them at 10", answerLabel("Tell them at 10 "))
    }

    private fun question(text: String) = PendingQuestion(text, QuestionKind.YES_NO, askedAtMs = 1L)

    private fun note(text: String, answer: String?) = StatusNote(0L, StatusNoteKind.QUESTION, text, answer)
}
