package io.github.m4r1vs.heycomputer.markdown

import java.util.regex.Pattern

/** What stands below each other in an answer with cards. */
internal sealed interface AnswerPart {
    data class Text(val blocks: List<Block>) : AnswerPart

    /** The widget with this index. */
    data class Card(val index: Int) : AnswerPart
}

/**
 * Each of the [widgets], a name and a kind as for [claimSlots], in the place of its slot in [blocks]. Those without
 * one are at the end. A slot in a list or a quote is none: a card needs the whole width.
 */
internal fun answerParts(blocks: List<Block>, widgets: List<Pair<String, String>>): List<AnswerPart> {
    val claims = claimSlots(blocks.filterIsInstance<Block.WidgetSlot>().map { it.target }, widgets)
    val parts = mutableListOf<AnswerPart>()
    val text = mutableListOf<Block>()
    fun endText() {
        if (text.isNotEmpty()) parts += AnswerPart.Text(text.toList())
        text.clear()
    }
    var slot = 0
    for (block in blocks) {
        if (block !is Block.WidgetSlot) {
            text += block
            continue
        }
        // The text goes on around a card that is still to come.
        val index = claims.slots[slot++] ?: continue
        endText()
        parts += AnswerPart.Card(index)
    }
    endText()
    return parts + claims.unplaced.map(AnswerPart::Card)
}

/**
 * Whether [markdown] is nothing but places for cards, so that there is no text to show, to copy or to read out. What
 * is such a place is decided as in `crates/hc-markdown/src/pieces.rs`: a paragraph of its own, and nothing beside it.
 * While it [isGrowing], its end can be the beginning of one.
 */
internal fun hasNoText(markdown: String, isGrowing: Boolean = false): Boolean {
    val paragraphs = markdown.split(BLANK_LINES).map { it.lines().filter(String::isNotBlank) }.filter { it.isNotEmpty() }
    return paragraphs.withIndex().all { (index, lines) ->
        val slot = SLOT.matcher(lines.singleOrNull() ?: return@all false)
        // The end is one if it fits so far, and only needs more.
        slot.matches() || isGrowing && index == paragraphs.lastIndex && slot.hitEnd()
    }
}

/**
 * A growing [markdown] without its last line while that can still become the place of a card, which nobody should read.
 * If it turns out to be something else, it is there with the next letter.
 */
internal fun withoutUnfinishedSlot(markdown: String): String {
    val start = markdown.lastIndexOf('\n') + 1
    val slot = SLOT.matcher(markdown.substring(start))
    return if (!slot.matches() && slot.hitEnd()) markdown.substring(0, start) else markdown
}

private val BLANK_LINES = Regex("""\r?\n(?:[ \t]*\r?\n)+""")

// With four spaces before it, it would be code.
private val SLOT = Pattern.compile(""" {0,3}::widget\[ *[A-Za-z0-9_-]{1,64} *][ \t]*""")
