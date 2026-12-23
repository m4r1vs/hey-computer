package io.github.m4r1vs.heycomputer.markdown

import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.text.LineBreaker
import android.graphics.text.MeasuredText
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFontFamilyResolver
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextGeometricTransform
import androidx.compose.ui.unit.Density
import java.text.BreakIterator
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

    /** The left and right edges of every character, in one line for each hard break. */
    private val bounds = FloatArray(text.length * 4)

    private fun left(index: Int) = bounds[index * 4]

    private fun right(index: Int) = bounds[index * 4 + 2]

    fun run(): InlineLayout {
        if (text.isEmpty()) return inline
        val flat = measurer.measure(
            text,
            style.copy(textIndent = null),
            softWrap = false,
            placeholders = inline.placeholdersIn(text),
        )
        val indent = with(density) { style.textIndent?.firstLine?.toPx() ?: 0f }
        if (flat.size.width + indent <= width) return inline
        flat.multiParagraph.fillBoundingBoxes(TextRange(0, text.length), bounds, 0)

        var room = width - indent
        var start = 0
        var word = 0
        val breaks = BreakIterator.getLineInstance(Locale.ENGLISH).apply { setText(breakable) }
        var next = breaks.next()
        while (next != BreakIterator.DONE) {
            val end = endWithoutSpace(word, next)
            if (end > word && right(end - 1) - left(start) > room) {
                val split = hyphenate(word, end, room - (left(word) - left(start)))
                if (split != null) {
                    hyphens += split.offset
                    stretch(start, split.offset, room - split.hyphenWidth)
                    start = split.offset
                    word = split.offset
                } else if (word > start) {
                    stretch(start, endWithoutSpace(start, word), room)
                    start = word
                } else {
                    // Longer than a line of its own. Android breaks it where the line ends.
                    val fitting = (start until end).firstOrNull { right(it) - left(start) > width } ?: end
                    start = fitting.coerceAtLeast(start + 1)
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
            next = breaks.next()
        }
        return withHyphens(InlineLayout(stretched.toAnnotatedString(), inline.content, inline.boxes))
    }

    private fun endWithoutSpace(start: Int, end: Int): Int {
        var last = end
        while (last > start && breakable[last - 1].isWhitespace() && breakable[last - 1] != '\u00A0') last--
        return last
    }

    private fun stretch(start: Int, end: Int, room: Float) {
        if (!justify) return
        val spaces = (start until end).filter { breakable[it] == ' ' }
        // A pixel less, so that no rounding pushes the last word out.
        val slack = room - (right(end - 1) - left(start)) - 1
        if (spaces.isEmpty() || slack <= 0) return
        for (space in spaces) {
            val natural = right(space) - left(space)
            if (natural <= 0) continue
            val wider = TextGeometricTransform(scaleX = 1 + slack / spaces.size / natural)
            stretched.addStyle(SpanStyle(textGeometricTransform = wider), space, space + 1)
        }
    }

    private class Split(val offset: Int, val hyphenWidth: Float)

    /** As much of a word as fits into [room], with its hyphen, by the patterns Android has. */
    private fun hyphenate(start: Int, end: Int, room: Float): Split? {
        // WebKit does not start a word in less than this.
        if (room <= with(density) { style.fontSize.toPx() } * 1.25f) return null
        val word = breakable.substring(start, end)
        if (word.count(Char::isLetter) < 5 || OBJECT_REPLACEMENT in word) return null
        val font = text.spanStyles.filter { it.start <= start && start < it.end }
            // The only size in em is the 1.em of InlineBuilder.build.
            .filter { !it.item.fontSize.isEm }
            .fold(style.toSpanStyle()) { merged, range -> merged.merge(range.item) }
        val typeface = fonts.resolve(
            font.fontFamily, font.fontWeight ?: FontWeight.Normal, font.fontStyle ?: FontStyle.Normal,
        ).value as Typeface
        val paint = Paint(Paint.SUBPIXEL_TEXT_FLAG or Paint.LINEAR_TEXT_FLAG).apply {
            this.typeface = typeface
            textSize = with(density) { font.fontSize.toPx() }
            textLocale = Locale.US
        }
        val measured = MeasuredText.Builder(word.toCharArray())
            .appendStyleRun(paint, word.length, false)
            .setComputeHyphenation(MeasuredText.Builder.HYPHENATION_MODE_NORMAL)
            .build()
        // Compose has the same, but does not tell a hyphen from a break at just any letter.
        val lines = LineBreaker.Builder()
            .setHyphenationFrequency(LineBreaker.HYPHENATION_FREQUENCY_FULL)
            .build()
            .computeLineBreaks(measured, LineBreaker.ParagraphConstraints().apply { setWidth(room) }, 0)
        if (lines.getEndLineHyphenEdit(0) != Paint.END_HYPHEN_EDIT_INSERT_HYPHEN) return null
        return Split(start + lines.getLineBreakOffset(0), paint.measureText("-"))
    }

    private fun withHyphens(broken: InlineLayout): InlineLayout {
        if (hyphens.isEmpty()) return broken
        val hyphenated = AnnotatedString.Builder()
        var from = 0
        for (offset in hyphens) {
            hyphenated.append(broken.text.subSequence(from, offset))
            hyphenated.append(LAYOUT_HYPHEN)
            from = offset
        }
        hyphenated.append(broken.text.subSequence(from, broken.text.length))
        fun moved(offset: Int) = offset + LAYOUT_HYPHEN.length * hyphens.count { it < offset }
        val boxes = broken.boxes.map { InlineBox(moved(it.start), moved(it.end), it.kind) }
        return InlineLayout(hyphenated.toAnnotatedString(), broken.content, boxes)
    }
}
