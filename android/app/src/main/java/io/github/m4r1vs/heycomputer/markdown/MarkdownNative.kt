package io.github.m4r1vs.heycomputer.markdown

import androidx.collection.LruCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

/**
 * `libhc_markdown.so`, which parses Markdown and lays out formulas for every client alike.
 *
 * Nothing here throws. Without the library, as in JVM tests, and for text it cannot handle, the
 * functions return null and the caller shows the source.
 */
object MarkdownNative {
    private val isAvailable: Boolean by lazy {
        runCatching { System.loadLibrary("hc_markdown") }.isSuccess
    }

    private external fun parse(utf8: ByteArray): ByteArray?

    private external fun plainText(utf8: ByteArray): ByteArray?

    private external fun withoutSlots(utf8: ByteArray): ByteArray?

    private external fun layoutMath(texUtf8: ByteArray, display: Boolean): ByteArray?

    fun document(markdown: String): MarkdownDocument? =
        call { parse(markdown.encodeToByteArray()) }
            ?.let { runCatching { MarkdownDocument.decode(it) }.getOrNull() }

    /** What a notification shows of [markdown]: its text without the markup. */
    fun textOf(markdown: String): String? = call { plainText(markdown.encodeToByteArray()) }

    /** The source of [markdown] without the places of its widgets, for the clipboard. Empty if it has nothing else. */
    fun sourceWithoutSlots(markdown: String): String? = call { withoutSlots(markdown.encodeToByteArray()) }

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

/**
 * Parsed answers by source. Without them an answer that comes back into view, or moves from one card
 * to another, would for a moment have the height of its source. A list that scrolls up to such an
 * answer jumps past it, again each time.
 */
object MarkdownDocuments {
    /** In letters of source. */
    private const val CACHE_LENGTH = 256 * 1024

    private val finished = object : LruCache<String, MarkdownDocument>(CACHE_LENGTH) {
        override fun sizeOf(key: String, value: MarkdownDocument) = key.length + 1
    }

    /** The one that streams. Its many versions would push the others out. */
    @Volatile
    private var streamed: ParsedMarkdown? = null

    /** Parses [markdown] and lays out its formulas, unless that is done. Not for the main thread. */
    fun load(markdown: String, streaming: Boolean = false): MarkdownDocument? {
        val known = known(markdown)?.takeIf { it.source == markdown }?.document
        val document = known ?: MarkdownNative.document(markdown) ?: return null
        document.layOutFormulas()
        keep(markdown, document, streaming)
        return document
    }

    internal fun keep(markdown: String, document: MarkdownDocument, streaming: Boolean) {
        if (streaming) {
            streamed = ParsedMarkdown(markdown, document)
        } else {
            finished.put(markdown, document)
            if (streamed?.source?.let(markdown::startsWith) == true) streamed = null
        }
    }

    /** Loads [answers] before they are looked at, the first ones first, as far as there is room. */
    suspend fun preload(answers: List<String>) = withContext(Dispatchers.Default) {
        var room = CACHE_LENGTH / 2
        for (answer in answers) {
            room -= answer.length
            if (room < 0) break
            ensureActive()
            load(answer)
        }
    }

    /**
     * What can be shown at once: [markdown] itself, or as much of it as was there when it streamed.
     * That must be most of it. Many an answer starts like another one that was just "Yes".
     */
    internal fun known(markdown: String): ParsedMarkdown? =
        finished[markdown]?.let { ParsedMarkdown(markdown, it) }
            ?: streamed?.takeIf { it.source.length * 2 > markdown.length && markdown.startsWith(it.source) }
}

private fun MarkdownDocument.layOutFormulas() {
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
                is Block.Details -> {
                    visit(block.summary)
                    visitBlocks(block.blocks)
                }
                is Block.Footnote -> visitBlocks(block.blocks)
                is Block.Table -> (block.rows + listOf(block.header)).flatten().forEach(::visit)
                is Block.Math -> MathLayouts.of(block.tex, display = true)
                is Block.Code, is Block.WidgetSlot, Block.Rule -> Unit
            }
        }
    }
    visitBlocks(blocks)
}
