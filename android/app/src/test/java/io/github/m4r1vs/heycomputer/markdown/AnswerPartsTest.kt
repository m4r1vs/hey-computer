package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AnswerPartsTest {
    private fun text(text: String) = Block.Paragraph(listOf(Inline.Text(text)))
    private val plan = "plan" to "day_plan"
    private val album = "album" to "album_of_the_day"

    @Test
    fun aCardStandsAtItsSlotAndTheOthersAtTheEnd() {
        val blocks = listOf(text("a"), Block.WidgetSlot("album"), text("b"), text("c"))
        val expected = listOf(
            AnswerPart.Text(listOf(text("a"))),
            AnswerPart.Card(1),
            AnswerPart.Text(listOf(text("b"), text("c"))),
            AnswerPart.Card(0),
        )
        assertEquals(expected, answerParts(blocks, listOf(plan, album)))
    }

    @Test
    fun aSlotWithoutItsCardDoesNotPartTheText() {
        val blocks = listOf(text("a"), Block.WidgetSlot("album"), text("b"))
        assertEquals(listOf(AnswerPart.Text(listOf(text("a"), text("b")))), answerParts(blocks, emptyList()))
    }

    @Test
    fun anAnswerCanBeOnlyCards() {
        assertEquals(listOf(AnswerPart.Card(0), AnswerPart.Card(1)), answerParts(emptyList(), listOf(plan, album)))
        for (markdown in listOf("", "  \n", "::widget[plan]", "::widget[plan]\n\n::widget[album]\n", "\n  ::widget[ a ]  \r\n\r\n")) {
            assertTrue(markdown, hasNoText(markdown))
        }
        for (markdown in listOf("Hello", "::widget[plan]\n\nHello", "::warning")) {
            assertFalse(markdown, hasNoText(markdown))
        }
        for (markdown in listOf("::wid", "::widget[plan]\n\n::widget[alb", "  ::widget[a]")) {
            assertTrue(markdown, hasNoText(markdown, isGrowing = true))
        }
        assertFalse("nothing comes after it", hasNoText("::wid"))
        // As in `crates/hc-markdown/src/slots.rs`.
        val lookalikes = listOf(
            "```\n::widget[a]\n```", "    ::widget[a]", "`::widget[a]`", "- ::widget[a]\n- b", "> ::widget[a]",
            "Text ::widget[a]", "One\n::widget[a]", "::widget[a b]", "::widget[a] Good morning", "::widget[a",
        )
        for (markdown in lookalikes) assertFalse(markdown, hasNoText(markdown))
        assertFalse(hasNoText("::widget[a] Good", isGrowing = true))
    }

    @Test
    fun aPlaceForACardIsNotReadWhileItIsWritten() {
        val before = "It stays wet.\n\n"
        val slot = "::widget[weather-1]"
        for (end in 1 until slot.length) assertEquals(before, withoutUnfinishedSlot(before + slot.take(end)))
        assertEquals("# Rain\n", withoutUnfinishedSlot("# Rain\n  ::wid"))
        assertEquals("", withoutUnfinishedSlot("::widget[ a"))
        val shown = listOf(
            before + slot, "$before$slot\n\nTake a coat", before, "Dry", "It is 7:", "Text ::wid", "- ::wid", "> ::wid",
            "    ::wid", "::warning", "::widget[a b", "::widget[a] Good",
        )
        for (markdown in shown) assertEquals(markdown, withoutUnfinishedSlot(markdown))
    }
}
