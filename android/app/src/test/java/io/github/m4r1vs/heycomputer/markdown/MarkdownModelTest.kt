package io.github.m4r1vs.heycomputer.markdown

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MarkdownModelTest {
    private val golden = MarkdownDocument.decode(
        checkNotNull(javaClass.getResource("/markdown-golden.json")).readText(),
    )

    /** The file is made by `crates/hc-markdown`. A node it lacks would go untested here. */
    @Test
    fun theGoldenTreeHoldsEveryKindOfNode() {
        val blocks = mutableListOf<Block>()
        val inlines = mutableListOf<Inline>()
        fun visit(inline: Inline) {
            inlines += inline
            when (inline) {
                is Inline.Strong -> inline.content.forEach(::visit)
                is Inline.Emphasis -> inline.content.forEach(::visit)
                is Inline.Strike -> inline.content.forEach(::visit)
                is Inline.Link -> inline.content.forEach(::visit)
                else -> Unit
            }
        }
        fun visit(block: Block) {
            blocks += block
            when (block) {
                is Block.Heading -> block.content.forEach(::visit)
                is Block.Paragraph -> block.content.forEach(::visit)
                is Block.BulletOrNumberList -> block.items.forEach { it.blocks.forEach(::visit) }
                is Block.Quote -> block.blocks.forEach(::visit)
                is Block.Callout -> block.blocks.forEach(::visit)
                is Block.Details -> {
                    block.summary.forEach(::visit)
                    block.blocks.forEach(::visit)
                }
                is Block.Footnote -> block.blocks.forEach(::visit)
                is Block.Table -> (block.header + block.rows.flatten()).flatten().forEach(::visit)
                is Block.Code, is Block.Math, is Block.WidgetSlot, Block.Rule -> Unit
            }
        }
        golden.blocks.forEach(::visit)

        assertEquals(
            setOf(
                Block.Heading::class, Block.Paragraph::class, Block.Rule::class,
                Block.BulletOrNumberList::class, Block.Quote::class, Block.Callout::class,
                Block.Details::class,
                Block.Code::class, Block.Table::class, Block.Math::class, Block.Footnote::class,
                Block.WidgetSlot::class,
            ),
            blocks.map { it::class }.toSet(),
        )
        assertEquals(
            setOf(
                Inline.Text::class, Inline.Code::class, Inline.Math::class, Inline.DisplayMath::class,
                Inline.SoftBreak::class, Inline.HardBreak::class, Inline.Strong::class,
                Inline.Emphasis::class, Inline.Strike::class, Inline.Link::class, Inline.Image::class,
                Inline.FootnoteRef::class,
            ),
            inlines.map { it::class }.toSet(),
        )
        val lists = blocks.filterIsInstance<Block.BulletOrNumberList>()
        assertTrue(lists.any { it.start == null } && lists.any { it.start != null })
        assertTrue(lists.flatMap { it.items }.map { it.checked }.containsAll(listOf(null, true, false)))
        val images = inlines.filterIsInstance<Inline.Image>()
        assertTrue(images.any { it.url == null } && images.any { it.url != null })
    }

    @Test
    fun aFormulaIsGlyphsAndRules() {
        val layout = MathLayout.decode(
            """{"width":1.5,"ascent":0.7,"descent":0.2,"items":[
                {"type":"glyph","id":7,"x":0,"y":-0.4,"size":0.7},
                {"type":"rule","x":0,"y":-0.25,"width":1.5,"height":0.04}]}""",
        )
        assertEquals(MathItem.Glyph(id = 7, x = 0f, y = -0.4f, size = 0.7f), layout.items[0])
        assertEquals(MathItem.Rule(x = 0f, y = -0.25f, width = 1.5f, height = 0.04f), layout.items[1])
    }

    @Test
    fun theDeepestTreeOfTheParserIsDecoded() {
        val depth = 64
        val json = """{"type":"quote","blocks":[""".repeat(depth) + "]}".repeat(depth)
        var block: Block? = MarkdownDocument.decode("""{"blocks":[$json]}""").blocks.single()
        var found = 0
        while (block is Block.Quote) {
            found++
            block = block.blocks.firstOrNull()
        }
        assertEquals(depth, found)
    }

    @Test
    fun withoutTheLibraryThereIsNoDocument() {
        assertNull(MarkdownNative.document("*text*"))
        assertNull(MarkdownNative.textOf("*text*"))
        assertNull(MarkdownNative.formula("x", display = false))
    }
}
