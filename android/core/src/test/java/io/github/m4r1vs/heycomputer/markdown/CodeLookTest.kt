package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CodeLookTest {
    /** Also fails if the app no longer finds `/code.json`, or that has a token which this app does not know. */
    @Test
    fun everyTokenHasALook() {
        assertEquals(CodeToken.entries.toSet(), CodeLook.shared.keys)
        for (look in CodeLook.shared.values) {
            for (color in listOf(look.light, look.dark)) assertTrue(color, Regex("#[0-9a-f]{6}").matches(color))
        }
    }

    @Test
    fun aColorIsOpaque() {
        val look = CodeLook("#010203", "#a0b0c0")
        assertEquals(0xFF010203, look.argb(isDark = false))
        assertEquals(0xFFA0B0C0, look.argb(isDark = true))
    }
}
