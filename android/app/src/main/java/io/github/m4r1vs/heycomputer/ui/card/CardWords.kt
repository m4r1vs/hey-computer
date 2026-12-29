package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.intl.LocaleList
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import io.github.m4r1vs.heycomputer.widget.CardRoom

/** Android breaks no word after its hyphen by itself. */
internal fun breakingAtHyphens(text: String) = text.replace(HYPHEN, "$0\u200B")

private val HYPHEN = Regex("(?<=\\p{L})-(?=\\p{L})")

/**
 * For a [text] in as much of the [room] as it has: rather two even lines than one with a single word below it. With
 * hyphens, Android would then break words that have room, so only a text with one that has none gets them.
 */
internal fun TextStyle.balanced(text: String, room: CardRoom): TextStyle =
    if (hasRoom(text, room)) copy(lineBreak = LineBreak.Heading, hyphens = Hyphens.None) else hyphenated(text)

/** A word that is longer than the line is torn apart without a hyphen otherwise. */
internal fun TextStyle.hyphenatedIn(text: String, room: CardRoom): TextStyle =
    if (hasRoom(text, room)) this else hyphenated(text)

/**
 * Hyphens where a line needs them. The phone looks for the places in its own language, and in English there are none in
 * a word with an umlaut: that would be torn apart.
 */
internal fun TextStyle.hyphenated(text: String): TextStyle =
    copy(hyphens = Hyphens.Auto, localeList = if (text.any { it in "äöüÄÖÜß" }) LocaleList("de") else localeList)

private fun TextStyle.hasRoom(text: String, room: CardRoom): Boolean =
    longestWord(text) * LETTER * fontSize.value * room.fontScale <= room.width

private fun longestWord(text: String) = text.split(' ', '\u200B').maxOf { it.length }

/** Whether [meta] at the end of a row with an icon leaves enough room for each word of the [title]. */
internal fun hasRoomBeside(meta: String, title: String, room: CardRoom): Boolean {
    val words = longestWord(title) * TITLE_LETTER + meta.length * META_LETTER
    return words * room.fontScale <= room.width - BESIDE_WORDS
}

private const val TITLE_LETTER = 8f
private const val META_LETTER = 7.5f

/** What pads the row, its icon and the space between the two. */
private const val BESIDE_WORDS = 84f

/** How wide a letter is, as a part of the size. In a long word none of them is wider for long. */
private const val LETTER = 0.58f
