package io.github.m4r1vs.heycomputer.ui.components

import org.junit.Assert.assertEquals
import org.junit.Test

class TurnLookTest {
    /** Also fails if the app no longer finds the shared file, or a value in it. */
    @Test
    fun namesTheNumberOfSteps() {
        val words = TurnLook.shared.words
        assertEquals("1 step", words.steps(1))
        assertEquals("3 steps", words.steps(3))
    }
}
