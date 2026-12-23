package io.github.m4r1vs.heycomputer.markdown

import java.text.BreakIterator
import java.util.Locale

/*
 * What an answer can hold but no prose does: words, paragraphs and markup without end. Laying them
 * out in full would stop the main thread for seconds.
 */

/** A longer paragraph is left to Android: neither hyphenated nor justified, with lines of one height. */
private const val LONGEST_PARAGRAPH = 2000

/** A text of more parts loses its markup. Android looks through all of them for each line. */
internal const val MOST_PARTS = 400

/** Longer ones are addresses, keys or noise, of which no pattern knows where to break them. */
internal const val LONGEST_WORD = 60

/** A paragraph with a longer one is left to Android like a long paragraph. */
internal const val MOST_IN_ONE_PIECE = 500

internal fun List<Inline>.isLong(): Boolean = sumOf { it.length } > LONGEST_PARAGRAPH

private val Inline.length: Int
    get() = when (this) {
        is Inline.Text -> text.length
        is Inline.Code -> text.length
        is Inline.Math -> tex.length
        is Inline.DisplayMath -> tex.length
        is Inline.Image -> alt.length
        is Inline.FootnoteRef, Inline.SoftBreak, Inline.HardBreak -> 1
        else -> children.sumOf { it.length }
    }

private val Inline.children: List<Inline>
    get() = when (this) {
        is Inline.Strong -> content
        is Inline.Emphasis -> content
        is Inline.Strike -> content
        is Inline.Link -> content
        else -> emptyList()
    }

/** How many parts there are at all depths, not counting plain text and the ends of lines. */
internal fun List<Inline>.parts(): Int = sumOf { inline ->
    when (inline) {
        is Inline.Text, Inline.SoftBreak, Inline.HardBreak -> 0
        else -> 1 + inline.children.parts()
    }
}

/** What there is to read, without markup. */
internal fun List<Inline>.text(): String = buildString {
    fun append(inline: Inline) {
        when (inline) {
            is Inline.Text -> append(inline.text)
            is Inline.Code -> append(inline.text)
            is Inline.Math -> append(inline.tex)
            is Inline.DisplayMath -> append(inline.tex)
            is Inline.Image -> append(inline.alt)
            is Inline.FootnoteRef -> append(inline.number)
            Inline.SoftBreak, Inline.HardBreak -> append(' ')
            else -> inline.children.forEach(::append)
        }
    }
    this@text.forEach(::append)
}

/** Where a line may end, with the start and the end of the text. */
internal fun String.lineBreaks(): IntArray {
    val breaks = BreakIterator.getLineInstance(Locale.ENGLISH)
    breaks.setText(this)
    return generateSequence(breaks.first()) { breaks.next().takeIf { it != BreakIterator.DONE } }
        .toList()
        .toIntArray()
}
