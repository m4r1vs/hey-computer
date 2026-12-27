package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertEquals
import org.junit.Test

class TabStopsTest {
    private fun line(vararg runs: String) = TabStops().let { tabs -> runs.joinToString("") { tabs.expand(it) } }

    @Test
    fun aTabGoesToTheNextStopAlsoAcrossRuns() {
        assertEquals("        return", line("\t\t", "return"))
        assertEquals("a   b", line("a\tb"))
        assertEquals("ab  c", line("a", "b", "\tc"))
        assertEquals("abcd    e", line("abcd\t", "e"))
        assertEquals("no tab", line("no ", "tab"))
    }
}
