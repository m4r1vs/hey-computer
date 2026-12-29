package io.github.m4r1vs.heycomputer.widget

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CardHeadTest {
    @Test
    fun besideEachOtherTheyStandOnOneLine() {
        assertEquals("the words are below", 130, headHeight(80, 50, 6, isBeside = false))
        assertEquals("the number is higher", 86, headHeight(80, 50, 6, isBeside = true))
        assertEquals("the words are", 100, headHeight(80, 100, 6, isBeside = true))
    }

    @Test
    fun wordsCanBeReadOnTheEndOfAWhitePhoto() {
        val dark = 0.0045f
        val photo = fadeAt(1 - MOST_LAP).let { part -> if (part <= 0.04045f) part / 12.92f else Math.pow((part + 0.055) / 1.055, 2.4).toFloat() }
        // `onSurfaceVariant` in the dark.
        assertTrue((0.56f + 0.05f) / (photo + dark + 0.05f) >= 4.5f)
    }
}
