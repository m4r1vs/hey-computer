package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test

class MarkdownLayoutTest {
    private fun text(text: String) = Block.Paragraph(listOf(Inline.Text(text)))

    private fun widths(minimum: List<Int>, preferred: List<Int>, available: Int) =
        columnWidths(minimum.toIntArray(), preferred.toIntArray(), available)

    @Test
    fun columnsShareTheWidthByTheirContent() {
        assertArrayEquals(intArrayOf(20, 60), widths(listOf(10, 10), listOf(10, 30), 80))
    }

    @Test
    fun noColumnIsNarrowerThanItsLongestWord() {
        assertArrayEquals(intArrayOf(50, 50), widths(listOf(50, 10), listOf(50, 150), 100))
        assertArrayEquals(intArrayOf(40, 60), widths(listOf(10, 60), listOf(100, 100), 100))
    }

    @Test
    fun aTableIsWiderThanThePageOnlyIfItsWordsDoNotFit() {
        assertArrayEquals(intArrayOf(70, 60), widths(listOf(70, 60), listOf(200, 90), 100))
        for (available in 131..400) {
            assertEquals(available, widths(listOf(70, 60, 1), listOf(200, 90, 0), available).sum())
        }
    }

    @Test
    fun theLargerOfTwoMarginsSeparatesBlocks() {
        val blocks = listOf(text("a"), text("b"), Block.Rule, Block.Heading(2, emptyList()))
        assertEquals(listOf(0f, 1.2f, 4.25f, 4.25f), gapsBetween(blocks, BlockPlace()))
    }

    @Test
    fun aListPassesOnTheMarginsOfItsContent() {
        val code = Block.Code(lang = "", raw = "x", lines = emptyList())
        val list = Block.BulletOrNumberList(
            tight = false,
            items = listOf(ListItem(blocks = listOf(text("a"))), ListItem(blocks = listOf(text("b"), code))),
        )
        assertEquals(1.45f, marginsOf(list, BlockPlace(), isLast = false).bottom)
        assertEquals(listOf(0f, 0.45f), gapsBetweenItems(list.items, BlockPlace().inside(list)))
    }

    @Test
    fun theLastBlockOfDetailsHasNoMarginBelow() {
        val details = Block.Details(open = true, summary = emptyList(), blocks = listOf(text("a"), text("b")))
        val inside = BlockPlace().inside(details)
        assertEquals(1.45f, marginsOf(details, BlockPlace(), isLast = true).bottom)
        assertEquals(listOf(0f, 1.2f), gapsBetween(details.blocks, inside))
        assertEquals(0f, bottomOf(details.blocks, inside))
    }

    @Test
    fun aSlotLeavesTheBlocksAroundItWhereTheyAre() {
        val around = listOf(text("a"), Block.Heading(2, emptyList()))
        val shown = blocksToShow(listOf(around[0], Block.WidgetSlot("transit_board"), around[1]))
        assertEquals(around, shown)
        assertEquals(gapsBetween(around, BlockPlace()), gapsBetween(shown, BlockPlace()))
    }

    @Test
    fun displayMathAndWebImagesStandAlone() {
        val image = Inline.Image("https://a.example/b.png", "b")
        val paragraph = Block.Paragraph(
            listOf(
                Inline.Text("before "), Inline.DisplayMath("x"), Inline.SoftBreak, image, Inline.Text(" "),
                Inline.Link("https://a.example", listOf(image)), Inline.Text(" after"),
            ),
        )
        assertEquals(
            listOf(
                text("before "), Block.Math("x"), Block.Paragraph(listOf(image)),
                Block.Paragraph(listOf(Inline.Link("https://a.example", listOf(image)))), text(" after"),
            ),
            splitParagraph(paragraph),
        )
        val unavailable = Block.Paragraph(listOf(Inline.Text("a "), Inline.Image(null, "b")))
        assertEquals(listOf(unavailable), splitParagraph(unavailable))
    }
}
