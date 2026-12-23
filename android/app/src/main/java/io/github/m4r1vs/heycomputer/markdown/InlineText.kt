package io.github.m4r1vs.heycomputer.markdown

import android.content.ClipData
import android.graphics.fonts.Font
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import java.util.Locale
import kotlin.math.max
import kotlin.math.round

/** What every part of an answer needs to draw itself. */
@Immutable
internal class MarkdownContext(
    val theme: MarkdownTheme,
    val mathFont: Font?,
    val onLinkClick: (String) -> Unit,
)

internal val LocalMarkdown = staticCompositionLocalOf<MarkdownContext> {
    error("only within AssistantMarkdown")
}

/** Something drawn behind a range of the text. */
internal class InlineBox(val start: Int, val end: Int, val kind: Kind) {
    enum class Kind(val paddingY: Float, val radius: Float) {
        CODE(0.16f, 4f),
        IMAGE(0.34f, 8f),
    }
}

internal class InlineLayout(
    val text: AnnotatedString,
    val content: Map<String, InlineTextContent>,
    val boxes: List<InlineBox>,
) {
    /** What a `TextMeasurer` has to know about the inline content in [text]. */
    fun placeholdersIn(text: AnnotatedString): List<AnnotatedString.Range<Placeholder>> =
        text.getStringAnnotations(0, text.length).mapNotNull { range ->
            content[range.item]?.let { AnnotatedString.Range(it.placeholder, range.start, range.end) }
        }

    /** [text] for finding line breaks: the source that stands for a formula is one object. */
    fun breakableText(): String {
        val chars = text.text.toCharArray()
        for (range in placeholdersIn(text)) {
            chars.fill(WORD_JOINER, range.start, range.end)
            chars[range.start] = OBJECT_REPLACEMENT
        }
        return String(chars)
    }
}

@Composable
internal fun InlineText(
    content: List<Inline>,
    style: TextStyle,
    modifier: Modifier = Modifier,
) {
    val markdown = LocalMarkdown.current
    val inline = remember(content, style, markdown) { layOutInline(content, style, markdown) }
    InlineText(inline, style, modifier)
}

@Composable
internal fun InlineText(inline: InlineLayout, style: TextStyle, modifier: Modifier = Modifier) {
    val theme = LocalMarkdown.current.theme
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    BasicText(
        text = inline.text,
        modifier = modifier.drawBehind {
            layout?.let { for (box in inline.boxes) drawInlineBox(box, it, theme) }
        },
        style = style,
        onTextLayout = { layout = it },
        inlineContent = inline.content,
    )
}

internal fun layOutInline(
    content: List<Inline>,
    style: TextStyle,
    markdown: MarkdownContext,
    uppercase: Boolean = false,
): InlineLayout {
    val shown = if (content.parts() > MOST_PARTS) listOf(Inline.Text(content.text())) else content
    return InlineBuilder(style, markdown, uppercase, shown.isLong()).apply { append(shown) }.build()
}

/** The number of a footnote, as it stands above its text. */
internal fun superscript(text: String, style: TextStyle, markdown: MarkdownContext): InlineLayout =
    InlineBuilder(style, markdown, uppercase = false).apply { appendSuperscript(text) }.build()

/** Padding within the text: as wide as asked, never stretched to justify a line, never its end. */
internal const val PAD = '\u2007'

private const val WORD_JOINER = '\u2060'
internal const val OBJECT_REPLACEMENT = '\uFFFC'

/**
 * Breaks a word where the layout wants it: a hyphen, and a space without width, since Android does
 * not break after a hyphen alone. Together they can be told from a hyphen of the answer.
 */
internal const val LAYOUT_HYPHEN = "-\u200B"

/** The advance of [PAD] in Reforma, in em. */
private const val PAD_ADVANCE = 0.6f

/** Reforma has no arrows, and those Android puts in are smaller and lower than a browser's. */
private val ARROWS = Regex("[\u2190-\u21FF]+")
private val ARROW_STYLE = SpanStyle(fontFamily = JetBrainsMonoFontFamily)

/** Distances from the baseline to the top and bottom of a line, in CSS pixels. */
private class LineBox(val above: Float, val below: Float)

/** The box CSS gives text: its font's height in whole pixels, and the rest of the line around it. */
private fun lineBox(ascent: Float, descent: Float, fontSize: Float, lineHeight: Float): LineBox {
    val up = round(ascent * fontSize)
    val down = round(descent * fontSize)
    val above = (lineHeight * fontSize - up - down) / 2 + up
    return LineBox(above, lineHeight * fontSize - above)
}

private const val REFORMA_ASCENT = 1.088f
private const val REFORMA_DESCENT = 0.247f
internal const val REFORMA_HEIGHT = REFORMA_ASCENT + REFORMA_DESCENT
private const val MONO_ASCENT = 1.02f
private const val MONO_DESCENT = 0.3f

private class InlineBuilder(
    private val style: TextStyle,
    private val markdown: MarkdownContext,
    private val uppercase: Boolean,
    private val isLong: Boolean = false,
) {
    private val theme = markdown.theme

    /** Headings have lines of one height, whatever is in them, and long text has no time for it. */
    private val fitLines = !isLong && style.lineHeightStyle?.mode != LineHeightStyle.Mode.Fixed
    private val out = AnnotatedString.Builder()
    private val content = mutableMapOf<String, InlineTextContent>()
    private val boxes = mutableListOf<InlineBox>()

    /** In CSS pixels, which are sp here. */
    private val fontSize = style.fontSize.value
    private val lineHeight = style.lineHeight.value
    private val line = lineBox(REFORMA_ASCENT, REFORMA_DESCENT, fontSize, lineHeight)
    private var struck = false
    private var color = style.color
    private var endsWithSpace = true
    private var firstTallLine = -1

    fun append(inlines: List<Inline>) {
        for (inline in inlines) append(inline)
    }

    private fun append(inline: Inline) {
        when (inline) {
            is Inline.Text -> appendText(inline.text)
            is Inline.Code -> appendCode(inline.text)
            is Inline.Math -> appendMath(inline.tex, display = false)
            is Inline.DisplayMath -> appendMath(inline.tex, display = true)
            Inline.SoftBreak -> appendText(" ")
            Inline.HardBreak -> {
                out.append('\n')
                endsWithSpace = true
            }
            is Inline.Strong -> out.withStyle(SpanStyle(fontWeight = FontWeight.Bold)) {
                append(inline.content)
            }
            is Inline.Emphasis -> out.withStyle(SpanStyle(fontStyle = FontStyle.Italic)) {
                append(inline.content)
            }
            is Inline.Strike -> {
                val before = struck
                struck = true
                out.withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) {
                    append(inline.content)
                }
                struck = before
            }
            is Inline.Link -> appendLink(inline)
            is Inline.Image -> appendImage(inline)
            is Inline.FootnoteRef -> withColor(theme.link) { appendSuperscript("${inline.number}") }
        }
    }

    /** White space collapses as in HTML. */
    private fun appendText(text: String) {
        val shown = StringBuilder()
        for (char in if (uppercase) text.uppercase(Locale.ROOT) else text) {
            val isSpace = char == ' ' || char == '\n' || char == '\t' || char == '\r'
            if (!isSpace) shown.append(char) else if (!endsWithSpace) shown.append(' ')
            endsWithSpace = isSpace
        }
        val start = out.length
        out.append(shown.toString())
        if (isLong) return
        for (arrows in ARROWS.findAll(shown)) {
            out.addStyle(ARROW_STYLE, start + arrows.range.first, start + arrows.range.last + 1)
        }
    }

    private fun withColor(color: Color, append: () -> Unit) {
        val before = this.color
        this.color = color
        out.withStyle(SpanStyle(color = color)) { append() }
        this.color = before
    }

    private fun appendLink(link: Inline.Link) {
        if (!isOpenableUrl(link.url)) {
            withColor(theme.link) { append(link.content) }
            return
        }
        val annotation = LinkAnnotation.Clickable(
            tag = link.url,
            styles = TextLinkStyles(
                pressedStyle = SpanStyle(textDecoration = TextDecoration.Underline),
            ),
        ) { markdown.onLinkClick(link.url) }
        out.withLink(annotation) { withColor(theme.link) { append(link.content) } }
    }

    private fun appendCode(text: String) {
        val size = 1f * REM
        fit(lineBox(MONO_ASCENT, MONO_DESCENT, size, lineHeight))
        box(InlineBox.Kind.CODE, padding = 0.4f * REM) {
            out.withStyle(SpanStyle(fontFamily = JetBrainsMonoFontFamily, fontSize = size.sp)) {
                endsWithSpace = false
                appendText(text)
            }
        }
    }

    private fun box(kind: InlineBox.Kind, padding: Float, append: () -> Unit) {
        val start = out.length
        appendPad(padding)
        append()
        appendPad(padding)
        endsWithSpace = false
        boxes += InlineBox(start, out.length, kind)
    }

    private fun appendPad(width: Float) {
        val pad = SpanStyle(
            fontFamily = Reforma1969FontFamily,
            fontWeight = FontWeight.Normal,
            fontStyle = FontStyle.Normal,
            fontSize = (width / PAD_ADVANCE).sp,
        )
        out.withStyle(pad) { append(PAD) }
    }

    /** What stands for an image that is not there (yet). */
    private fun appendImage(image: Inline.Image) {
        val size = 0.8f * REM
        val text = lineBox(MONO_ASCENT, MONO_DESCENT, size, 1.4f)
        val around = (0.34f + 0.85f) * REM + 1
        fit(LineBox(text.above + around, text.below + around))
        val label = image.alt.trim().ifEmpty {
            image.url.orEmpty().substringBefore('?').substringBefore('#').substringAfterLast('/')
        }
        box(InlineBox.Kind.IMAGE, padding = 0.72f * REM + 1) {
            val chip = SpanStyle(
                color = theme.mutedText,
                fontFamily = JetBrainsMonoFontFamily,
                fontSize = size.sp,
            )
            out.withStyle(chip) {
                append("🖼️")
                appendPad(0.4f * REM)
                append(if (label.isEmpty()) "Image unavailable" else "Image unavailable: $label")
            }
        }
    }

    fun appendSuperscript(text: String) {
        val size = fontSize / 1.2f
        val raise = fontSize / 3 + 1
        val box = lineBox(REFORMA_ASCENT, REFORMA_DESCENT, size, lineHeight)
        fit(LineBox(box.above + raise, box.below - raise))
        val shift = BaselineShift(raise / (REFORMA_ASCENT * size))
        out.withStyle(SpanStyle(fontSize = size.sp, baselineShift = shift)) { append(text) }
        endsWithSpace = false
    }

    private fun appendMath(tex: String, display: Boolean) {
        val layout = MathLayouts.of(tex, display)
        if (layout == null || markdown.mathFont == null) {
            appendCode(tex)
            return
        }
        val size = 1.06f * fontSize
        val text = lineBox(REFORMA_ASCENT, REFORMA_DESCENT, size, lineHeight)
        fit(LineBox(max(text.above, layout.ascent * size), max(text.below, layout.descent * size)))

        val padding = 0.1f * REM
        val id = "math:${content.size}"
        out.appendInlineContent(id, tex)
        endsWithSpace = false
        val color = color
        val struck = struck
        // Reaches from the baseline up to half an em, so that it never decides the line's height.
        // The formula is drawn beyond it.
        content[id] = inlineContent(layout.width * size + 2 * padding, 0.5f * fontSize) {
            Canvas(Modifier.fillMaxSize().semantics { contentDescription = tex }) {
                // Android enlarges small sizes more than large ones, so all follow the text's.
                val scale = fontSize.sp.toPx() / fontSize
                val pixels = size * scale
                val origin = Offset(padding * scale, this.size.height)
                drawFormula(layout, markdown.mathFont, origin, pixels, color)
                if (struck) {
                    val top = origin.y + (0.52f * (layout.ascent + layout.descent) - layout.ascent) * pixels
                    drawRect(color, Offset(0f, top), Size(this.size.width, 0.08f * pixels))
                }
            }
        }
    }

    private fun inlineContent(width: Float, height: Float, draw: @Composable () -> Unit) =
        InlineTextContent(
            Placeholder((width / fontSize).em, (height / fontSize).em, PlaceholderVerticalAlign.AboveBaseline),
        ) { draw() }

    /**
     * Makes the line this stands on as high as [box] needs, which a line height cannot do. Two
     * placeholders without width push it up from the baseline and down from the top of the letters.
     */
    private fun fit(box: LineBox) {
        if (!fitLines) return
        if (box.above - line.above < 0.3f && box.below - line.below < 0.3f) return
        if (firstTallLine < 0) firstTallLine = out.length
        val above = max(box.above, line.above) / fontSize
        val below = max(box.below, line.below) / fontSize
        appendStrut(above, PlaceholderVerticalAlign.AboveBaseline)
        appendStrut(REFORMA_ASCENT + below, PlaceholderVerticalAlign.TextTop)
    }

    private fun appendStrut(height: Float, align: PlaceholderVerticalAlign) {
        val id = "strut:${content.size}"
        out.appendInlineContent(id, PAD.toString())
        content[id] = InlineTextContent(Placeholder(0.em, height.em, align)) {}
    }

    fun build(): InlineLayout {
        if (firstTallLine >= 0) {
            // Android hands the height of a line on to the next as long as that begins in the same
            // span, so each word gets one of its own. Not within a formula, which would be laid out
            // once for each of them.
            var start = firstTallLine
            val text = InlineLayout(out.toAnnotatedString(), content, boxes).breakableText()
            while (start < text.length) {
                val end = text.indexOf(' ', start).let { if (it < 0) text.length else it + 1 }
                out.addStyle(SpanStyle(fontSize = 1.em), start, end)
                start = end
            }
        }
        return InlineLayout(out.toAnnotatedString(), content, boxes)
    }
}

/** A box that wraps is cut at the line ends, as `box-decoration-break: slice` does it. */
private fun DrawScope.drawInlineBox(box: InlineBox, layout: TextLayoutResult, theme: MarkdownTheme) {
    val fontSize = if (box.kind == InlineBox.Kind.CODE) 1f * REM else 0.8f * REM
    val scale = fontSize.sp.toPx() / fontSize
    val padding = box.kind.paddingY * REM * scale
    val (up, down) = when (box.kind) {
        InlineBox.Kind.CODE ->
            MONO_ASCENT * fontSize * scale + padding to MONO_DESCENT * fontSize * scale + padding
        InlineBox.Kind.IMAGE -> lineBox(MONO_ASCENT, MONO_DESCENT, fontSize, 1.4f).let {
            it.above * scale + padding + 1.dp.toPx() to it.below * scale + padding + 1.dp.toPx()
        }
    }
    val end = box.end.coerceAtMost(layout.layoutInput.text.length)
    if (box.start >= end) return
    val firstLine = layout.getLineForOffset(box.start)
    val lastLine = layout.getLineForOffset(end - 1)
    val radius = CornerRadius(box.kind.radius.dp.toPx())
    for (line in firstLine..lastLine) {
        val from = if (line == firstLine) {
            layout.getHorizontalPosition(box.start, usePrimaryDirection = true)
        } else {
            layout.getLineLeft(line)
        }
        val to = if (line == lastLine) {
            // The end of a line's last letter is a position on that line only.
            layout.getBoundingBox(end - 1).right
        } else {
            layout.getLineRight(line)
        }
        val baseline = layout.getLineBaseline(line)
        val startCorner = if (line == firstLine) radius else CornerRadius.Zero
        val endCorner = if (line == lastLine) radius else CornerRadius.Zero
        val shape = Path().apply {
            addRoundRect(
                RoundRect(
                    from, baseline - up, to, baseline + down,
                    topLeftCornerRadius = startCorner,
                    topRightCornerRadius = endCorner,
                    bottomRightCornerRadius = endCorner,
                    bottomLeftCornerRadius = startCorner,
                ),
            )
        }
        when (box.kind) {
            InlineBox.Kind.CODE -> drawPath(shape, theme.inlineCode)
            InlineBox.Kind.IMAGE -> {
                drawPath(shape, theme.subtleSurface)
                val dash = PathEffect.dashPathEffect(floatArrayOf(3.dp.toPx(), 2.dp.toPx()))
                drawPath(shape, theme.strongBorder, style = Stroke(1.dp.toPx(), pathEffect = dash))
            }
        }
    }
}

/** Leaves out of a copy what only the layout needs: a command must not carry it into a shell. */
internal class CleanClipboard(private val clipboard: Clipboard) : Clipboard by clipboard {
    override suspend fun setClipEntry(clipEntry: ClipEntry?) {
        val text = clipEntry?.clipData?.takeIf { it.itemCount == 1 }?.getItemAt(0)?.text
        clipboard.setClipEntry(
            if (text == null) clipEntry else ClipEntry(ClipData.newPlainText("", withoutLayoutCharacters(text))),
        )
    }
}

internal fun withoutLayoutCharacters(text: CharSequence): String =
    text.toString().replace(LAYOUT_HYPHEN, "").filter { it != PAD }
