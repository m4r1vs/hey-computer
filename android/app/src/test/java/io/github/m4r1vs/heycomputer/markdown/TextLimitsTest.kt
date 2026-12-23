package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test

class TextLimitsTest {
    @Test
    fun partsAreCountedAtAllDepths() {
        val nested = Inline.Strong(listOf(Inline.Text("a"), Inline.Emphasis(listOf(Inline.Code("b")))))
        assertEquals(3, listOf(Inline.Text("c"), nested, Inline.HardBreak).parts())
    }

    @Test
    fun theTextIsWhatThereIsToRead() {
        val content = listOf(
            Inline.Text("a "),
            Inline.Strong(listOf(Inline.Text("b"), Inline.Code("c"))),
            Inline.SoftBreak,
            Inline.Text("d"),
        )
        assertEquals("a bc d", content.text())
    }

    @Test
    fun aLineMayEndAfterASpaceAndAtTheEnds() {
        assertArrayEquals(intArrayOf(0, 4, 8, 11), "one two six".lineBreaks())
        assertArrayEquals(intArrayOf(0), "".lineBreaks())
        assertArrayEquals(intArrayOf(0, 11, 13), "well-known a-".lineBreaks())
    }
}
