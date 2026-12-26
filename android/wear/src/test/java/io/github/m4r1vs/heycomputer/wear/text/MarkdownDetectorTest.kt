package io.github.m4r1vs.heycomputer.wear.text

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MarkdownDetectorTest {
    @Test
    fun plainProseDoesNotRequirePhoneHandoff() {
        assertFalse(MarkdownDetector.requiresPhoneHandoff("It is 18°C and sunny in Berlin."))
        assertFalse(MarkdownDetector.requiresPhoneHandoff("First paragraph.\n\nSecond paragraph."))
        assertFalse(MarkdownDetector.requiresPhoneHandoff("Tickets cost $5 and $10 ($5_000-$10_000 total)."))
        assertFalse(MarkdownDetector.requiresPhoneHandoff("Check the variable foo_bar_baz in settings."))
    }

    @Test
    fun simpleInlineEmphasisAllowedAndStripped() {
        val text = "The meeting is at **3:00 PM** in *Room 4* with __Alex__."
        assertFalse(MarkdownDetector.requiresPhoneHandoff(text))
        assertEquals("The meeting is at 3:00 PM in Room 4 with Alex.", MarkdownDetector.prepareWatchPlainText(text))
    }

    @Test
    fun structuralAndUnrenderableMarkdownRequiresPhoneHandoff() {
        assertTrue(MarkdownDetector.requiresPhoneHandoff("# Heading\nSome text"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("Here are items:\n- First\n- Second"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("Steps:\n1. Open settings\n2. Tap Wi-Fi"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("| Name | Value |\n| --- | --- |\n| A | 1 |"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("```kotlin\nprintln(1)\n```"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("Run `nix build .#wear` now."))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("See [the docs](https://example.com)."))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("> Quoted line"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("Solve \$x^2 + y^2 = z^2\$."))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("$$\nE = mc^2\n$$"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("Morning brief ::widget[weather]"))
        assertTrue(MarkdownDetector.requiresPhoneHandoff("<details><summary>More</summary>Hi</details>"))
    }
}
