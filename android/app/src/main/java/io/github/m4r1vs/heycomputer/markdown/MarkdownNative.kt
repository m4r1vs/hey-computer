package io.github.m4r1vs.heycomputer.markdown

import android.util.LruCache

/**
 * `libhc_markdown.so`, which parses Markdown and lays out formulas for every client alike.
 *
 * Nothing here throws. Without the library, as in JVM tests, and for text it cannot handle, the
 * functions return null and the caller shows the source.
 */
object MarkdownNative {
    val isAvailable: Boolean by lazy {
        runCatching { System.loadLibrary("hc_markdown") }.isSuccess
    }

    private external fun parse(utf8: ByteArray): ByteArray?

    private external fun plainText(utf8: ByteArray): ByteArray?

    private external fun layoutMath(texUtf8: ByteArray, display: Boolean): ByteArray?

    fun document(markdown: String): MarkdownDocument? =
        call { parse(markdown.encodeToByteArray()) }
            ?.let { runCatching { MarkdownDocument.decode(it) }.getOrNull() }

    /** What a notification shows of [markdown]: its text without the markup. */
    fun textOf(markdown: String): String? = call { plainText(markdown.encodeToByteArray()) }

    fun formula(tex: String, display: Boolean): MathLayout? =
        call { layoutMath(tex.encodeToByteArray(), display) }
            ?.let { runCatching { MathLayout.decode(it) }.getOrNull() }

    private inline fun call(function: () -> ByteArray?): String? {
        if (!isAvailable) return null
        return runCatching { function()?.decodeToString() }.getOrNull()
    }
}

/**
 * Formula layouts by source. The parse fills it in the background ([layOutFormulas]), so that
 * drawing finds them ready.
 */
internal object MathLayouts {
    private class Entry(val layout: MathLayout?)

    private val entries = LruCache<Pair<String, Boolean>, Entry>(256)

    /** Null if the formula cannot be laid out. */
    fun of(tex: String, display: Boolean): MathLayout? {
        val key = tex to display
        val entry = entries[key]
            ?: Entry(MarkdownNative.formula(tex, display)).also { entries.put(key, it) }
        return entry.layout
    }
}

internal fun MarkdownDocument.layOutFormulas() {
    fun visit(content: List<Inline>) {
        for (inline in content) {
            when (inline) {
                is Inline.Math -> MathLayouts.of(inline.tex, display = false)
                is Inline.DisplayMath -> MathLayouts.of(inline.tex, display = true)
                is Inline.Strong -> visit(inline.content)
                is Inline.Emphasis -> visit(inline.content)
                is Inline.Strike -> visit(inline.content)
                is Inline.Link -> visit(inline.content)
                is Inline.Text, is Inline.Code, is Inline.Image, is Inline.FootnoteRef,
                Inline.SoftBreak, Inline.HardBreak,
                -> Unit
            }
        }
    }

    fun visitBlocks(blocks: List<Block>) {
        for (block in blocks) {
            when (block) {
                is Block.Heading -> visit(block.content)
                is Block.Paragraph -> visit(block.content)
                is Block.BulletOrNumberList -> block.items.forEach { visitBlocks(it.blocks) }
                is Block.Quote -> visitBlocks(block.blocks)
                is Block.Callout -> visitBlocks(block.blocks)
                is Block.Footnote -> visitBlocks(block.blocks)
                is Block.Table -> (block.rows + listOf(block.header)).flatten().forEach(::visit)
                is Block.Math -> MathLayouts.of(block.tex, display = true)
                is Block.Code, Block.Rule -> Unit
            }
        }
    }
    visitBlocks(blocks)
}
