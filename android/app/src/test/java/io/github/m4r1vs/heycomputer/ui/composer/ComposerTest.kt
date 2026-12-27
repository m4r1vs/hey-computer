package io.github.m4r1vs.heycomputer.ui.composer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ComposerTest {
    @Test
    fun textCanBeSentWhileATurnRuns() {
        assertEquals(ComposerAction.DICTATE, composerAction(isListening = false, hasText = false, canCancel = false))
        assertEquals(ComposerAction.CANCEL, composerAction(isListening = false, hasText = false, canCancel = true))
        assertEquals(ComposerAction.SEND, composerAction(isListening = false, hasText = true, canCancel = true))
        assertEquals(ComposerAction.STOP, composerAction(isListening = true, hasText = true, canCancel = true))
    }

    @Test
    fun theFirstLineStaysWhereItWasWhenTheTextWraps() {
        val one = goal(text = 24, isWrapped = false)
        val wrapped = goal(text = 24, isWrapped = true)
        assertEquals(80, one.height)
        assertEquals(one.textTop, wrapped.textTop)
        assertEquals(80 + 24 + one.textTop, wrapped.height)
        assertEquals(wrapped.height + 24, goal(text = 48, isWrapped = true).height)
    }

    @Test
    fun aNoticeOfOneLineDoesNotMakeTheBarHigher() {
        val short = goal(text = 24, notice = 20, isWrapped = false)
        assertEquals(80, short.height)
        assertEquals(18, short.textTop)
        assertEquals(goal(text = 24, isWrapped = true), goal(text = 24, notice = 20, isWrapped = true))
        // Two lines of it do, with some room around them.
        val long = goal(text = 24, notice = 48, isWrapped = false)
        assertEquals(96, long.height)
        assertEquals(12, long.textTop)
    }

    @Test
    fun largeTextStillFits() {
        val goal = barGoal(row = 80, line = 90, text = 90, notice = 0, gap = 4, isWrapped = false)
        assertTrue(goal.height >= 90)
        assertEquals(0, goal.textTop)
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
    fun aDictatedTextIsNotAnEcho() {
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

    private fun goal(text: Int, isWrapped: Boolean, notice: Int = 0) =
        barGoal(row = 80, line = 24, text = text, notice = notice, gap = 4, isWrapped = isWrapped)
}
