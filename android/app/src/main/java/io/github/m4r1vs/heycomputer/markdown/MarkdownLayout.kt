package io.github.m4r1vs.heycomputer.markdown

import kotlin.math.max

/*
 * The arithmetic of `assets/viewer.css` that Compose has no counterpart for: collapsing margins and
 * the widths of table columns. Margins are in rem.
 */

/** What of a block's surroundings the style sheet's selectors look at. */
internal data class BlockPlace(
    val parent: Parent = Parent.DOCUMENT,
    val inQuote: Boolean = false,
    val inCallout: Boolean = false,
    /** The lists around it, which decide the bullet. */
    val listDepth: Int = 0,
) {
    enum class Parent {
        DOCUMENT,
        QUOTE,
        CALLOUT,
        DETAILS,

        /** An item of a list without blank lines: its text is no `<p>`. */
        TIGHT_ITEM,
        LOOSE_ITEM,
        FOOTNOTE,
    }

    val inItem: Boolean get() = parent == Parent.TIGHT_ITEM || parent == Parent.LOOSE_ITEM

    fun inside(block: Block): BlockPlace = when (block) {
        is Block.Quote -> copy(parent = Parent.QUOTE, inQuote = true)
        is Block.Callout -> copy(parent = Parent.CALLOUT, inCallout = true)
        is Block.Details -> copy(parent = Parent.DETAILS)
        is Block.BulletOrNumberList -> copy(
            parent = if (block.tight) Parent.TIGHT_ITEM else Parent.LOOSE_ITEM,
            listDepth = listDepth + 1,
        )
        is Block.Footnote -> copy(parent = Parent.FOOTNOTE)
        else -> this
    }
}

internal data class Margins(val top: Float, val bottom: Float)

internal val HEADING_SIZES = floatArrayOf(2f, 1.56f, 1.3f, 1.15f, 1.05f, 1.05f)
internal const val ITEM_GAP = 0.42f

/** The font size of the text around them, which gives a rule its margin. */
private const val BODY_SIZE = 1.25f

/**
 * The space a block keeps to its neighbours. Lists and footnotes have neither padding nor border, so
 * the margins of what they begin and end with reach through them.
 */
internal fun marginsOf(block: Block, place: BlockPlace, isLast: Boolean): Margins {
    val own = when (block) {
        is Block.Heading -> {
            val size = HEADING_SIZES[block.level.coerceIn(1, 6) - 1]
            Margins(1.8f * size, 0.55f * size)
        }
        is Block.Paragraph -> if (block.isImage) {
            if (place.inItem) Margins(0.75f, 0.75f) else Margins(1.25f, 1.25f)
        } else {
            Margins(
                0f,
                when {
                    place.parent == BlockPlace.Parent.TIGHT_ITEM -> 0f
                    place.inQuote && isLast -> 0f
                    place.inItem -> 0.45f
                    place.inCallout -> 0.6f
                    else -> 1.2f
                },
            )
        }
        is Block.BulletOrNumberList -> if (place.inItem) Margins(0.32f, 0.2f) else Margins(0f, 1.2f)
        is Block.Quote -> Margins(1.4f, 1.4f)
        is Block.Callout, is Block.Details, is Block.Code -> Margins(1.45f, 1.45f)
        is Block.Table, is Block.Math -> Margins(1.5f, 1.5f)
        Block.Rule -> Margins(3.4f * BODY_SIZE, 3.4f * BODY_SIZE)
        is Block.Footnote, is Block.WidgetSlot -> Margins(0f, 0f)
    }
    val endsItsBox = isLast && (place.parent == BlockPlace.Parent.CALLOUT || place.parent == BlockPlace.Parent.DETAILS)
    val bottom = if (endsItsBox) 0f else own.bottom
    return when (block) {
        is Block.BulletOrNumberList -> {
            val inside = place.inside(block)
            val first = block.items.firstOrNull()?.blocks.orEmpty()
            val last = block.items.lastOrNull()?.blocks.orEmpty()
            Margins(max(own.top, topOf(first, inside)), max(bottom, bottomOf(last, inside)))
        }
        // It begins with its number, which holds the margins of what follows back.
        is Block.Footnote -> Margins(0f, max(bottom, bottomOf(block.blocks, place.inside(block))))
        else -> Margins(own.top, bottom)
    }
}

internal fun topOf(blocks: List<Block>, place: BlockPlace): Float =
    blocks.firstOrNull()?.let { marginsOf(it, place, isLast = blocks.size == 1).top } ?: 0f

internal fun bottomOf(blocks: List<Block>, place: BlockPlace): Float =
    blocks.lastOrNull()?.let { marginsOf(it, place, isLast = true).bottom } ?: 0f

/** The space above each block but the first: the larger of the two margins that meet there. */
internal fun gapsBetween(blocks: List<Block>, place: BlockPlace): List<Float> =
    blocks.mapIndexed { index, block ->
        if (index == 0) {
            0f
        } else {
            max(
                marginsOf(blocks[index - 1], place, isLast = false).bottom,
                marginsOf(block, place, isLast = index == blocks.lastIndex).top,
            )
        }
    }

/** The space above each item but the first. */
internal fun gapsBetweenItems(items: List<ListItem>, place: BlockPlace): List<Float> =
    items.mapIndexed { index, item ->
        if (index == 0) {
            0f
        } else {
            maxOf(
                ITEM_GAP,
                bottomOf(items[index - 1].blocks, place),
                topOf(item.blocks, place),
            )
        }
    }

/** The web image that this paragraph consists of, after [splitParagraph]. */
internal val Block.Paragraph.image: Inline.Image?
    get() = when (val only = content.singleOrNull()) {
        is Inline.Image -> only
        is Inline.Link -> only.content.singleOrNull() as? Inline.Image
        else -> null
    }?.takeIf { it.url != null }

private val Block.Paragraph.isImage: Boolean get() = image != null

/**
 * The blocks to lay out one below the other. A slot is none, as `AnswerParts.kt` has already put the
 * cards in their places: even an empty one would keep the margins on its two sides from meeting.
 */
internal fun blocksToShow(blocks: List<Block>): List<Block> =
    blocks.filter { it !is Block.WidgetSlot }.flatMap(::splitParagraph)

/**
 * Formulas in `$$` and web images are blocks within the paragraph on the desktop, so the text ends
 * before them and goes on after them.
 */
internal fun splitParagraph(block: Block): List<Block> {
    if (block !is Block.Paragraph) return listOf(block)
    val parts = mutableListOf<Block>()
    val text = mutableListOf<Inline>()
    fun endText() {
        val isSpace = text.all {
            it is Inline.SoftBreak || it is Inline.HardBreak || it is Inline.Text && it.text.isBlank()
        }
        if (!isSpace) {
            parts += Block.Paragraph(text.toList())
        }
        text.clear()
    }
    for (inline in block.content) {
        val alone = Block.Paragraph(listOf(inline))
        when {
            inline is Inline.DisplayMath -> {
                endText()
                parts += Block.Math(inline.tex)
            }
            alone.isImage -> {
                endText()
                parts += alone
            }
            else -> text += inline
        }
    }
    endText()
    return if (parts.size <= 1 && parts.firstOrNull() is Block.Paragraph?) listOf(block) else parts
}

/**
 * Column widths as WebKit's `AutoTableLayout` finds them for a table of full width: in proportion to
 * the widest content of each column, but none below its longest word. If the words alone do not fit,
 * the table becomes wider than [available].
 */
internal fun columnWidths(minimum: IntArray, preferred: IntArray, available: Int): IntArray {
    val widths = minimum.copyOf()
    if (minimum.sum() >= available) return widths

    var rest = available.toFloat()
    var restPreferred = preferred.sumOf { max(it, 1) }.toFloat()
    for (column in widths.indices) {
        val share = max(preferred[column], 1)
        val width = max(widths[column], (rest * share / restPreferred).toInt())
        rest -= width
        restPreferred -= share
        widths[column] = width
    }

    // Columns held at their minimum took more than their share: the others give it back.
    var excess = widths.sum() - available
    var shrinkable = widths.indices.sumOf { widths[it] - minimum[it] }
    for (column in widths.indices.reversed()) {
        if (excess <= 0 || shrinkable <= 0) break
        val slack = widths[column] - minimum[column]
        val cut = (excess.toLong() * slack / shrinkable).toInt()
        widths[column] -= cut
        excess -= cut
        shrinkable -= slack
    }
    return widths
}
