package io.github.m4r1vs.heycomputer.ui.composer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ComposerTest {
    @Test
    fun textComesBeforeStoppingAndSaysWhatItDoes() {
        fun action(isListening: Boolean = false, hasText: Boolean = false, isRunning: Boolean = false) = composerAction(
            isListening,
            hasText,
            sendAs = if (isRunning) ComposerAction.QUEUE else ComposerAction.SEND,
            canStop = isRunning,
        )
        assertEquals(ComposerAction.SEND, action())
        assertEquals(ComposerAction.SEND, action(hasText = true))
        assertEquals(ComposerAction.STOP, action(isRunning = true))
        assertEquals(ComposerAction.QUEUE, action(hasText = true, isRunning = true))
        assertEquals(ComposerAction.HEARD, action(isListening = true, hasText = true, isRunning = true))
        val asked = composerAction(isListening = false, hasText = false, sendAs = ComposerAction.ANSWER, canStop = true)
        assertEquals(ComposerAction.ANSWER, asked)
    }

    @Test
    fun theBarIsAsHighAsItsButtonNeedsUntilTheTextWraps() {
        assertEquals(BarGoal(80, 28, false), barGoal(row = 80, text = 24, inset = 24, isWrapped = false))
        assertEquals(BarGoal(124, 24, true), barGoal(row = 80, text = 20, inset = 24, isWrapped = true))
        assertEquals(BarGoal(144, 24, true), barGoal(row = 80, text = 40, inset = 24, isWrapped = true))
    }

    @Test
    fun largeTextStillFits() {
        assertEquals(BarGoal(90, 0, false), barGoal(row = 80, text = 90, inset = 24, isWrapped = false))
    }

    @Test
    fun whatWasTypedAndComesBackLateIsAnEcho() {
        val typed = TypedText()
        assertFalse(typed.isNews("", known = ""))
        assertTrue(typed.isNews("a", known = ""))
        assertTrue(typed.isNews("ab", known = ""))
        assertFalse(typed.isNews("ab", known = ""))
        assertTrue(typed.isEcho("a"))
        assertTrue(typed.isEcho("ab"))
        assertFalse(typed.isEcho("ab"))
    }

    @Test
    fun aTextFromElsewhereIsNotAnEcho() {
        val typed = TypedText()
        typed.isNews("when", known = "")
        assertFalse(typed.isEcho("when does it leave"))
        assertTrue(typed.isEcho("when"))
    }

    @Test
    fun onlyTheWordsThatAreNewArrive() {
        val words = ArrivingWords("Tell me")
        assertEquals(emptyList<IntRange>(), words.words.map { it.range })
        words.hear("Tell me when")
        assertEquals(listOf(8..11), words.words.map { it.range })
        words.hear("Tell me when it")
        assertEquals(listOf(8..11, 13..14), words.words.map { it.range })
        words.hear("Tell us when it")
        assertEquals(listOf(5..6, 8..11, 13..14), words.words.map { it.range })
        words.hear("Tell")
        assertEquals(emptyList<IntRange>(), words.words.map { it.range })
    }

    @Test
    fun onlyTheNewestWordHasWeight() {
        val styles = withNewestWord("when does it").spanStyles
        assertEquals(listOf(10 to 12), styles.map { it.start to it.end })
        assertEquals(0, withNewestWord("").spanStyles.size)
    }

    @Test
    fun whatIsHeardFollowsWhatWasTyped() {
        assertEquals("Tell me when", heard("Tell me ", "when"))
        assertEquals("when", heard("", "when"))
        assertEquals("Tell me", heard("Tell me", ""))
    }
}
