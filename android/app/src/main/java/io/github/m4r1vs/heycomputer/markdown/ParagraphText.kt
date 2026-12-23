package io.github.m4r1vs.heycomputer.markdown

import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.text.LineBreaker
import android.graphics.text.MeasuredText
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextGeometricTransform
import androidx.compose.ui.unit.Density
import java.text.Bidi
import java.util.Locale

/**
 * A `<p>`: hyphenated, and with straight edges on both sides if [justify].
 *
 * Android has both, but not as a browser does it. It hyphenates only if it may also choose the
 * breaks by its own idea of a good paragraph, and it draws justified letters elsewhere than it says
 * they are, which would put links, the selection and the boxes of code beside their text. So the
 * breaks are found here: a word that is too long for the line gets a hyphen, and the spaces of
 * a full line are made wider.
 */
@Composable
internal fun ParagraphText(content: List<Inline>, style: TextStyle, justify: Boolean) {
    if (content.isLong()) {
        InlineText(content, style)
        return
    }
    val markdown = LocalMarkdown.current
    val density = LocalDensity.current
    val fonts = LocalFontFamilyResolver.current
    val measurer = rememberTextMeasurer(cacheSize = 0)
    BoxWithConstraints {
        val width = constraints.maxWidth
        val inline = remember(content, style, justify, markdown, fonts, density, width) {
            val inline = layOutInline(content, style, markdown)
            ParagraphBreaker(inline, style, justify, measurer, fonts, density, width).run()
        }
        InlineText(inline, style)
    }
}

private class ParagraphBreaker(
    private val inline: InlineLayout,
    private val style: TextStyle,
    private val justify: Boolean,
    private val measurer: TextMeasurer,
    private val fonts: FontFamily.Resolver,
    private val density: Density,
    private val width: Int,
) {
    private val text = inline.text
    private val breakable = inline.breakableText()
    private val stretched = AnnotatedString.Builder(text)
    private val hyphens = mutableListOf<Int>()

    /** Where each piece begins that cannot be broken at a space, and the end of the text. */
    private val pieces = breakable.lineBreaks()

    /**
     * The text with each piece on a line of its own. On the one long line that would do too, finding
     * a place takes time with the length of the line.
     */
    private lateinit var lines: TextLayoutResult

    /** Where each piece would begin on that one long line. */
    private val origins = FloatArray(pieces.size)

    /** Where the character at [offset] would begin on one long line, or the last one before it ends. */
    private fun place(offset: Int, piece: Int = pieceBefore(offset)): Float =
        origins[piece] + lines.getHorizontalPosition(offset + piece, usePrimaryDirection = true)

    private fun pieceBefore(offset: Int): Int {
        val found = pieces.binarySearch(offset)
        return if (found >= 0) found.coerceAtMost(pieces.size - 2) else -found - 2
    }

    private fun widthOf(start: Int, end: Int) = place(end) - place(start)

    private fun measure() {
        val onePerLine = buildAnnotatedString {
            for ((start, end) in pieces.asSequence().zipWithNext()) {
                append(text.subSequence(start, end))
                append('\n')
            }
        }
        lines = measurer.measure(
            onePerLine,
            style.copy(textIndent = null),
            softWrap = false,
            placeholders = inline.placeholdersIn(onePerLine),
        )
        for (piece in 0 until pieces.size - 1) {
            val end = pieces[piece + 1]
            // After a hard break there is no more of the line.
            origins[piece + 1] = place(if (breakable[end - 1] == '\n') end - 1 else end, piece)
        }
    }

    fun run(): InlineLayout {
        // Text from right to left is left to Android too: the widths below would be negative.
        if (text.isEmpty() || Bidi.requiresBidi(text.text.toCharArray(), 0, text.length)) return inline
        // Nor is there anything to gain in a word of many lines.
        if (pieces.asSequence().zipWithNext().any { (start, end) -> end - start > MOST_IN_ONE_PIECE }) return inline
        measure()

        var room = width - with(density) { style.textIndent?.firstLine?.toPx() ?: 0f }
        var start = 0
        var word = 0
        var piece = 1
        while (piece < pieces.size) {
            val next = pieces[piece]
            val end = endWithoutSpace(word, next)
            if (end > word && widthOf(start, end) > room) {
                val split = hyphenate(word, end, room - widthOf(start, word))
                if (split != null) {
                    hyphens += split.offset
                    stretch(start, split.offset, room - widthOf(start, word) - split.width)
                    start = split.offset
                    word = split.offset
                    room = width - split.restExcess
                    if (word < end) continue
                } else if (word > start) {
                    val endOfLine = endWithoutSpace(start, word)
                    stretch(start, endOfLine, room - widthOf(start, endOfLine))
                    start = word
                } else {
                    // Longer than a line of its own. Android breaks it where the line ends.
                    start = endOfFirstLine(start, end)
                    word = start
                }
                room = width.toFloat()
                if (word < end) continue
            }
            if (breakable[next - 1] == '\n') {
                start = next
                room = width.toFloat()
            }
            word = next
            piece++
        }
        return withHyphens(InlineLayout(stretched.toAnnotatedString(), inline.content, inline.boxes))
    }

    private fun endWithoutSpace(start: Int, end: Int): Int {
        var last = end
        while (last > start && breakable[last - 1].isWhitespace() && breakable[last - 1] != '\u00A0') last--
        return last
    }

    private fun endOfFirstLine(start: Int, end: Int): Int {
        var fits = start + 1
        var tooFar = end
        while (tooFar - fits > 1) {
            val middle = (fits + tooFar) / 2
            if (widthOf(start, middle) <= width) fits = middle else tooFar = middle
        }
        return fits
    }

    /** Spreads [room] over the spaces. */
    private fun stretch(start: Int, end: Int, room: Float) {
        if (!justify) return
        val spaces = (start until end).filter { breakable[it] == ' ' }
        // A pixel less, so that no rounding pushes the last word out.
        val slack = room - 1
        if (spaces.isEmpty() || slack <= 0) return
        for (space in spaces) {
            val natural = widthOf(space, space + 1)
            if (natural <= 0) continue
            val wider = TextGeometricTransform(scaleX = 1 + slack / spaces.size / natural)
            stretched.addStyle(SpanStyle(textGeometricTransform = wider), space, space + 1)
        }
    }

    /**
     * [width] is that of the part before [offset] with its hyphen, and [restExcess] by how much the
     * rest is wider than it was within the word. Both differ from it if the break takes a ligature
     * apart.
     */
    private class Split(val offset: Int, val width: Float, val restExcess: Float)

    /** As much of a word as fits into [room], with its hyphen, by the patterns Android has. */
    private fun hyphenate(start: Int, end: Int, room: Float): Split? {
        // WebKit does not start a word in less than this.
        if (room <= with(density) { style.fontSize.toPx() } * 1.25f) return null
        if (end - start > LONGEST_WORD || !hasOneFont(start, end)) return null
        val word = breakable.substring(start, end)
        if (word.count(Char::isLetter) < 5 || OBJECT_REPLACEMENT in word || PAD in word) return null
        val font = style.toSpanStyle().merge(fontAt(start))
        val typeface = fonts.resolve(
            font.fontFamily, font.fontWeight ?: FontWeight.Normal, font.fontStyle ?: FontStyle.Normal,
        ).value as Typeface
        val paint = Paint(Paint.SUBPIXEL_TEXT_FLAG or Paint.LINEAR_TEXT_FLAG).apply {
            this.typeface = typeface
            textSize = with(density) { font.fontSize.toPx() }
            textLocale = Locale.US
            fontFeatureSettings = font.fontFeatureSettings
        }
        val measured = MeasuredText.Builder(word.toCharArray())
            .appendStyleRun(paint, word.length, false)
            .setComputeHyphenation(MeasuredText.Builder.HYPHENATION_MODE_NORMAL)
            .build()
        var limit = room
        while (limit > 0) {
            // Compose has the same, but does not tell a hyphen from a break at just any letter.
            val lines = LineBreaker.Builder()
                .setHyphenationFrequency(LineBreaker.HYPHENATION_FREQUENCY_FULL)
                .build()
                .computeLineBreaks(measured, LineBreaker.ParagraphConstraints().apply { setWidth(limit) }, 0)
            if (lines.getEndLineHyphenEdit(0) != Paint.END_HYPHEN_EDIT_INSERT_HYPHEN) return null
            val length = lines.getLineBreakOffset(0)
            val partWidth = paint.measureText(word.substring(0, length) + "-")
            if (partWidth <= room) {
                val restWidth = paint.measureText(word, length, word.length)
                return Split(start + length, partWidth, restWidth - widthOf(start + length, end))
            }
            // It counted another hyphen than the one that is drawn.
            limit -= partWidth - room + 1
        }
        return null
    }

    private fun hasOneFont(start: Int, end: Int) = text.spanStyles.none {
        val changesWithin = it.start in start + 1..<end || it.end in start + 1..<end
        changesWithin && it.item.copy(color = Color.Unspecified, textDecoration = null) != SpanStyle()
    }

    private fun fontAt(offset: Int): SpanStyle =
        text.spanStyles.filter { it.start <= offset && offset < it.end }
            // The only size in em is the 1.em of InlineBuilder.build.
            .filter { !it.item.fontSize.isEm }
            .fold(SpanStyle()) { merged, range -> merged.merge(range.item) }

    private fun withHyphens(broken: InlineLayout): InlineLayout {
        if (hyphens.isEmpty()) return broken
        val hyphenated = AnnotatedString.Builder()
        var from = 0
        for (offset in hyphens) {
            hyphenated.append(broken.text.subSequence(from, offset))
            hyphenated.append(AnnotatedString(LAYOUT_HYPHEN, fontAt(offset - 1)))
            from = offset
        }
        hyphenated.append(broken.text.subSequence(from, broken.text.length))
        fun moved(offset: Int) = offset + LAYOUT_HYPHEN.length * hyphens.count { it < offset }
        val boxes = broken.boxes.map { InlineBox(moved(it.start), moved(it.end), it.kind) }
        return InlineLayout(hyphenated.toAnnotatedString(), broken.content, boxes)
    }
}
