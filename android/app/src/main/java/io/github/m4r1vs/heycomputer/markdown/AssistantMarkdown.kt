package io.github.m4r1vs.heycomputer.markdown

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextIndent
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.launch

/**
 * An answer as the desktop viewers show it, on whatever surface it is put.
 *
 * Parsing happens in the background, while [streaming] every [PARSE_INTERVAL_MS] at most; until the
 * next result is there, the last one stays. Text that cannot be parsed is shown as it is.
 *
 * [selectable] lets the reader select text over several blocks. [onLinkClick] gets web and mail
 * addresses only, and opens them in another app by default.
 */
@Composable
fun AssistantMarkdown(
    markdown: String,
    streaming: Boolean,
    modifier: Modifier = Modifier,
    theme: MarkdownTheme = rememberMarkdownTheme(),
    selectable: Boolean = false,
    onLinkClick: ((String) -> Unit)? = null,
) {
    val parsed = rememberParsedMarkdown(markdown, streaming)
    MarkdownSurface(theme, modifier, selectable, onLinkClick) {
        val document = parsed?.document
        when {
            document != null -> Blocks(document.blocks, BlockPlace(), theme.body)
            // Holds the place for the moment until the first result, so that nothing jumps.
            parsed == null -> BasicText(markdown.take(2000), Modifier.alpha(0f), theme.body)
            else -> BasicText(parsed.source, style = theme.body)
        }
    }
}

/**
 * An answer with its [widgets], a name and a kind as for [claimSlots], each where Computer put it. [card] draws the one
 * with an index. Its state stays when a later slot moves it.
 */
@Composable
internal fun AnswerMarkdown(
    markdown: String,
    streaming: Boolean,
    widgets: List<Pair<String, String>>,
    modifier: Modifier = Modifier,
    selectable: Boolean = false,
    onLinkClick: ((String) -> Unit)? = null,
    onTextClick: (() -> Unit)? = null,
    card: @Composable (index: Int) -> Unit,
) {
    val theme = rememberMarkdownTheme()
    val hasText = !hasNoText(markdown, isGrowing = streaming)
    val parsed = if (markdown.isBlank()) null else rememberParsedMarkdown(markdown, streaming)
    val parts = remember(parsed, widgets) { answerParts(parsed?.document?.blocks.orEmpty(), widgets) }
    val onText = if (onTextClick == null) Modifier else Modifier.clickable(onClick = onTextClick)
    MarkdownSurface(theme, modifier, selectable, onLinkClick) {
        Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(PART_GAP)) {
            if (hasText && parsed == null) {
                BasicText(markdown.take(2000), Modifier.alpha(0f), theme.body)
                // Where the cards of a stored answer belong is known in a moment. Those of a running one were there
                // before its text.
                if (!streaming) return@Column
            }
            if (hasText && parsed != null && parsed.document == null) BasicText(parsed.source, onText, theme.body)
            var texts = 0
            for (part in parts) {
                when (part) {
                    is AnswerPart.Text -> key("text", texts++) {
                        Box(onText) { Blocks(part.blocks, BlockPlace(), theme.body) }
                    }
                    is AnswerPart.Card -> key("card", part.index) { DisableSelection { card(part.index) } }
                }
            }
        }
    }
}

private val PART_GAP = 20.dp

/** A tree that is already there. */
@Composable
internal fun MarkdownTree(document: MarkdownDocument, theme: MarkdownTheme, modifier: Modifier = Modifier) {
    MarkdownSurface(theme, modifier, selectable = true, onLinkClick = null) {
        Blocks(document.blocks, BlockPlace(), theme.body)
    }
}

@Composable
private fun rememberParsedMarkdown(markdown: String, streaming: Boolean): ParsedMarkdown? {
    val latest by rememberUpdatedState(markdown)
    val parsed by produceState(remember { MarkdownDocuments.known(markdown) }, streaming) {
        snapshotFlow { if (streaming) withoutUnfinishedSlot(latest) else latest }
            .parsedAtMostEvery({ if (streaming) PARSE_INTERVAL_MS else 0L }) { source ->
                MarkdownDocuments.load(source, streaming)
            }
            .flowOn(Dispatchers.Default)
            .collect { value = it }
    }
    return parsed
}

@Composable
private fun MarkdownSurface(
    theme: MarkdownTheme,
    modifier: Modifier,
    selectable: Boolean,
    onLinkClick: ((String) -> Unit)?,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val open by rememberUpdatedState(onLinkClick ?: { url -> openLink(context, url) })
    val markdown = remember(theme, context) {
        MarkdownContext(theme, EulerMath.font(context)) { open(it) }
    }
    val clipboard = LocalClipboard.current
    val cleanClipboard = remember(clipboard) { CleanClipboard(clipboard) }
    CompositionLocalProvider(LocalMarkdown provides markdown, LocalClipboard provides cleanClipboard) {
        Box(modifier) {
            if (selectable) SelectionContainer { content() } else content()
        }
    }
}

internal fun openLink(context: Context, url: String) {
    val intent = Intent(Intent.ACTION_VIEW, url.toUri()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
        context.startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        // Nothing to open it with.
    }
}

@Composable
private fun Blocks(blocks: List<Block>, place: BlockPlace, style: TextStyle) {
    val split = remember(blocks) { blocksToShow(blocks) }
    val gaps = remember(split, place) { gapsBetween(split, place) }
    Column(Modifier.fillMaxWidth()) {
        split.forEachIndexed { index, block ->
            BlockView(block, place, style, Modifier.padding(top = gaps[index].rem))
        }
    }
}

@Composable
private fun BlockView(block: Block, place: BlockPlace, style: TextStyle, modifier: Modifier) {
    Box(modifier.fillMaxWidth()) {
        when (block) {
            is Block.Heading -> HeadingBlock(block, style)
            is Block.Paragraph -> ParagraphBlock(block, place, style)
            is Block.BulletOrNumberList -> ListBlock(block, place.inside(block), style)
            is Block.Quote -> QuoteBlock(block, place.inside(block), style)
            is Block.Callout -> CalloutBlock(block, place.inside(block), style)
            is Block.Details -> DetailsBlock(block, place.inside(block), style)
            is Block.Code -> CodeBlock(block, style)
            is Block.Table -> TableBlock(block, style)
            is Block.Math -> MathBlock(block, style)
            is Block.Footnote -> FootnoteBlock(block, place.inside(block), style)
            is Block.WidgetSlot -> Unit
            Block.Rule -> {
                val color = LocalMarkdown.current.theme.mutedText
                Box(
                    Modifier
                        .align(Alignment.Center)
                        .fillMaxWidth(0.3f)
                        .widthIn(max = 120.dp)
                        .height(1.5.dp)
                        .background(color),
                )
            }
        }
    }
}

@Composable
private fun ParagraphBlock(paragraph: Block.Paragraph, place: BlockPlace, style: TextStyle) {
    val image = paragraph.image
    val loaded = image?.url?.let { rememberImage(it) }
    when {
        loaded != null -> ImageBlock(loaded, image.alt, paragraph, place)
        place.inCallout && place.parent != BlockPlace.Parent.TIGHT_ITEM ->
            InlineText(paragraph.content, style.copy(fontSize = 1.12f.remText, lineHeight = 1.66.em))
        else -> InlineText(paragraph.content, style)
    }
}

@Composable
internal fun rememberImage(url: String): LoadedImage? =
    key(url) {
        produceState(MarkdownImages.cached(url)) {
            if (value == null) value = MarkdownImages.load(url)
        }.value
    }

@Composable
private fun ImageBlock(image: LoadedImage, alt: String, paragraph: Block.Paragraph, place: BlockPlace) {
    val markdown = LocalMarkdown.current
    val link = (paragraph.content.single() as? Inline.Link)?.url?.takeIf(::isOpenableUrl)
    val shape = RoundedCornerShape(10.dp)
    Box(
        Modifier.fillMaxWidth(),
        contentAlignment = if (place.inItem) Alignment.CenterStart else Alignment.Center,
    ) {
        Image(
            image.bitmap.asImageBitmap(),
            contentDescription = alt.ifBlank { null },
            contentScale = ContentScale.FillWidth,
            modifier = Modifier
                .width(image.width.dp + 2.dp)
                .clip(shape)
                .border(1.dp, markdown.theme.hairline, shape)
                .then(if (link == null) Modifier else Modifier.clickable { markdown.onLinkClick(link) }),
        )
    }
}

private const val HEADING_LINE_HEIGHT = 1.22f

@Composable
private fun HeadingBlock(heading: Block.Heading, style: TextStyle) {
    val theme = LocalMarkdown.current.theme
    val level = heading.level.coerceIn(1, 6)
    val fontSize = HEADING_SIZES[level - 1]
    val headingStyle = remember(style, theme, level) {
        style.copy(
            color = if (level >= 5) theme.secondaryText else theme.text,
            fontSize = fontSize.remText,
            fontWeight = FontWeight.Bold,
            lineHeight = HEADING_LINE_HEIGHT.em,
            // Less than the font asks for, which only this mode allows.
            lineHeightStyle = style.lineHeightStyle?.copy(mode = LineHeightStyle.Mode.Fixed),
            letterSpacing = (-0.005).em,
        )
    }
    val modifier = Modifier.fillMaxWidth().semantics { heading() }.withoutTextOverflow(fontSize)
    InlineText(heading.content, headingStyle, modifier)
}

/**
 * Compose makes the text higher than its lines where the letters do not fit into them. Here they run
 * into the margin, as in a browser.
 */
private fun Modifier.withoutTextOverflow(fontSize: Float) = layout { measurable, constraints ->
    val text = measurable.measure(constraints)
    val each = ((REFORMA_HEIGHT - HEADING_LINE_HEIGHT) / 2 * fontSize).remText.roundToPx()
    layout(text.width, (text.height - 2 * each).coerceAtLeast(0)) { text.place(0, -each) }
}

/** WebKit's bullets: their size and place follow from the font's height above the baseline. */
private const val BULLET_ASCENT = 18f

@Composable
private fun ListBlock(list: Block.BulletOrNumberList, place: BlockPlace, style: TextStyle) {
    val gaps = remember(list, place) { gapsBetweenItems(list.items, place) }
    Column(Modifier.fillMaxWidth()) {
        list.items.forEachIndexed { index, item ->
            Item(
                item = item,
                number = list.start?.plus(index),
                place = place,
                style = style,
                modifier = Modifier.padding(top = gaps[index].rem),
            )
        }
    }
}

@Composable
private fun Item(item: ListItem, number: Int?, place: BlockPlace, style: TextStyle, modifier: Modifier) {
    val checked = item.checked
    Layout(
        modifier = modifier.fillMaxWidth(),
        content = {
            Marker(checked, number, place.listDepth, style)
            if (checked == null) {
                Blocks(item.blocks, place, style)
            } else {
                TaskBlocks(item.blocks, place, style)
            }
        },
    ) { measurables, constraints ->
        val indent = 1.5f.rem.roundToPx()
        val marker = measurables[0].measure(Constraints())
        val content = measurables[1].measure(
            constraints.copy(
                minWidth = 0,
                maxWidth = (constraints.maxWidth - indent).coerceAtLeast(0),
                minHeight = 0,
            ),
        )
        layout(constraints.maxWidth, maxOf(content.height, marker.height)) {
            content.placeRelative(indent, 0)
            val baseline = content[FirstBaseline].takeIf { it >= 0 && it < Int.MAX_VALUE } ?: marker.height
            // A checkbox stands where the text begins, all other markers before it.
            val x = if (checked == null) indent - marker.width else indent
            marker.placeRelative(x, baseline - marker[FirstBaseline].let { if (it >= 0) it else marker.height })
        }
    }
}

/** The checkbox is part of the text on the desktop, so only the first line makes room for it. */
@Composable
private fun TaskBlocks(blocks: List<Block>, place: BlockPlace, style: TextStyle) {
    val indent = TextIndent(firstLine = (2f + (1.02f + 0.45f) * REM + 0.24f * 1.25f * REM).sp)
    val first = blocks.firstOrNull() as? Block.Paragraph
    val rest = if (first == null) blocks else blocks.drop(1)
    val all = remember(blocks) { listOf(first ?: Block.Paragraph(emptyList())) + rest }
    val gaps = remember(all, place) { gapsBetween(all, place) }
    Column(Modifier.fillMaxWidth()) {
        all.forEachIndexed { index, block ->
            BlockView(
                block,
                place,
                if (index == 0) style.copy(textIndent = indent) else style,
                Modifier.padding(top = gaps[index].rem),
            )
        }
    }
}

@Composable
private fun Marker(checked: Boolean?, number: Int?, depth: Int, style: TextStyle) {
    val theme = LocalMarkdown.current.theme
    when {
        checked != null -> Canvas(
            Modifier
                .size(width = 16.dp, height = 18.dp)
                .semantics { stateDescription = if (checked) "Done" else "Open" },
        ) { drawCheckbox(checked, theme) }

        number != null -> DisableSelection {
            BasicText("$number. ".replace(' ', '\u00A0'), style = style.copy(textIndent = null))
        }

        else -> Canvas(Modifier.size(width = (BULLET_ASCENT * 2 / 3 + 8).dp, height = BULLET_ASCENT.dp)) {
            val width = (BULLET_ASCENT / 3 + 0.5f).dp.toPx()
            val topLeft = Offset(0.5.dp.toPx(), (BULLET_ASCENT / 2).dp.toPx())
            val color = style.color
            when (depth) {
                1 -> drawOval(color, topLeft, Size(width, width))
                2 -> drawOval(
                    color, topLeft + Offset(0.5.dp.toPx(), 0.5.dp.toPx()),
                    Size(width, width), style = Stroke(1.dp.toPx()),
                )
                else -> drawRect(color, topLeft, Size(width, width))
            }
        }
    }
}

/** Its lower edge lies 4.5 pixels below the baseline, on which the canvas ends. */
private fun DrawScope.drawCheckbox(checked: Boolean, theme: MarkdownTheme) {
    val side = 13.5.dp.toPx()
    val topLeft = Offset(2.dp.toPx(), size.height + 4.5.dp.toPx() - side)
    val radius = 4.dp.toPx()
    if (!checked) {
        val line = 1.5.dp.toPx()
        drawRoundRect(theme.checkboxFill, topLeft, Size(side, side), CornerRadius(radius))
        drawRoundRect(
            theme.checkboxBorder,
            topLeft + Offset(line / 2, line / 2),
            Size(side - line, side - line),
            CornerRadius(radius - line / 2),
            style = Stroke(line),
        )
        return
    }
    drawRoundRect(theme.accent, topLeft, Size(side, side), CornerRadius(radius))
    val tick = Path().apply {
        moveTo(topLeft.x + 0.25f * side, topLeft.y + 0.54f * side)
        lineTo(topLeft.x + 0.44f * side, topLeft.y + 0.76f * side)
        lineTo(topLeft.x + 0.75f * side, topLeft.y + 0.28f * side)
    }
    drawPath(
        tick, theme.onAccent,
        style = Stroke(1.5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round),
    )
}

@Composable
private fun QuoteBlock(quote: Block.Quote, place: BlockPlace, style: TextStyle) {
    val theme = LocalMarkdown.current.theme
    Box(
        Modifier
            .fillMaxWidth()
            .cssBox(
                background = theme.surface,
                border = theme.accent,
                highlight = theme.highlight,
                borderWidth = 0.dp,
                leftBorderWidth = 3.dp,
                leftRadius = 0.dp,
                rightRadius = 10.dp,
            )
            .padding(start = 3.dp + 1.15f.rem, end = 1.15f.rem, top = 0.62f.rem, bottom = 0.62f.rem)
            .marginInside(quote.blocks, place),
    ) {
        Blocks(quote.blocks, place, remember(style) { style.copy(fontStyle = FontStyle.Italic) })
    }
}

@Composable
private fun DetailsBlock(details: Block.Details, place: BlockPlace, style: TextStyle) {
    val theme = LocalMarkdown.current.theme
    // Found again by its position in the answer, which a new parse does not change.
    var open by rememberSaveable { mutableStateOf(details.open) }
    // What is folded away is not composed. This remembers which blocks within it were open.
    val inside = rememberSaveableStateHolder()
    Column(
        Modifier
            .fillMaxWidth()
            .cssBox(background = theme.surface, border = theme.cardBorder, highlight = theme.highlight)
            .padding(1.dp),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(11.dp))
                .clickable(role = Role.Button) { open = !open }
                .semantics {
                    if (open) collapse { open = false; true } else expand { open = true; true }
                }
                .heightIn(min = 48.dp)
                .padding(horizontal = 1.1f.rem, vertical = 0.72f.rem),
        ) {
            // In the space that the first line leaves for it. It ends on the baseline.
            Canvas(Modifier.size(width = 0.dp, height = ARROW_HEIGHT.rem).alignBy { it.measuredHeight }) {
                drawArrow(open, theme.mutedText)
            }
            val summaryStyle = remember(style) {
                style.copy(fontWeight = FontWeight.Bold, textIndent = TextIndent(firstLine = 1.15f.remText))
            }
            InlineText(details.summary, summaryStyle, Modifier.alignByBaseline())
        }
        if (open) {
            inside.SaveableStateProvider("blocks") {
                Box(
                    Modifier.padding(start = 1.1f.rem, end = 1.1f.rem, bottom = 0.88f.rem)
                        .padding(bottom = bottomOf(details.blocks, place).rem),
                ) {
                    Blocks(details.blocks, place, style)
                }
            }
        }
    }
}

private const val ARROW_HEIGHT = 0.75f

/** The triangles that the desktop's font has for ▸ and ▾. */
private fun DrawScope.drawArrow(open: Boolean, color: Color) {
    val unit = size.height / 12
    val arrow = Path().apply {
        if (open) {
            moveTo(0.6f * unit, 3.6f * unit)
            relativeLineTo(11.4f * unit, 0f)
            relativeLineTo(-5.7f * unit, 6f * unit)
        } else {
            moveTo(3.4f * unit, 0.1f * unit)
            relativeLineTo(0f, 11.4f * unit)
            relativeLineTo(5.9f * unit, -5.7f * unit)
        }
        close()
    }
    drawPath(arrow, color)
}

/** A box with padding keeps the outer margins of its content inside. */
private fun Modifier.marginInside(blocks: List<Block>, place: BlockPlace, above: Float = 0f) =
    padding(top = maxOf(above, topOf(blocks, place)).rem, bottom = bottomOf(blocks, place).rem)

@Composable
private fun CalloutBlock(callout: Block.Callout, place: BlockPlace, style: TextStyle) {
    val theme = LocalMarkdown.current.theme
    Column(
        Modifier
            .fillMaxWidth()
            .cssBox(
                background = theme.surface,
                border = theme.cardBorder,
                highlight = theme.highlight,
                leftBorderWidth = 3.dp,
                shadows = theme.shadows,
            )
            .padding(start = 3.dp + 1.1f.rem, end = 1.dp + 1.1f.rem)
            .padding(vertical = 1.dp + 0.88f.rem),
    ) {
        BasicText(
            callout.title.uppercase(Locale.ROOT),
            style = theme.mono.copy(
                color = theme.callout(callout.kind),
                fontSize = 0.8f.remText,
                fontWeight = FontWeight.Bold,
                fontStyle = style.fontStyle,
                letterSpacing = 0.05.em,
                // The callout is outside of `.markdown-content`'s own rules, but inherits this.
                lineHeight = style.lineHeight,
            ),
        )
        Box(Modifier.marginInside(callout.blocks, place, above = 0.34f)) {
            Blocks(callout.blocks, place, style)
        }
    }
}

@Composable
private fun FootnoteBlock(footnote: Block.Footnote, place: BlockPlace, style: TextStyle) {
    val markdown = LocalMarkdown.current
    val label = remember(footnote.number, style, markdown) { superscript("${footnote.number}", style, markdown) }
    Column(Modifier.fillMaxWidth()) {
        InlineText(label, style)
        Blocks(footnote.blocks, place, style)
    }
}

private val COPY_BUTTON_SIZE = 48.dp
private const val CODE_LINE_HEIGHT = 1.65f

@Composable
private fun CodeBlock(code: Block.Code, style: TextStyle) {
    val theme = LocalMarkdown.current.theme
    val mono = remember(theme) { theme.mono.copy(lineHeight = CODE_LINE_HEIGHT.em) }
    val text = remember(code.lines, theme) {
        buildAnnotatedString {
            code.lines.forEachIndexed { index, line ->
                if (index > 0) append('\n')
                val tabs = TabStops()
                for (run in line) withStyle(codeStyle(run.token, theme)) { append(tabs.expand(run.text)) }
                // As wide as the copy button, so that the line can be scrolled out from under it.
                if (index == 0) append(PAD.toString().repeat(6))
            }
        }
    }
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val numbers = remember(code.lines.size) { (1..code.lines.size.coerceAtLeast(1)).joinToString("\n") }
    Box(
        Modifier
            .fillMaxWidth()
            .cssBox(
                background = theme.strongSurface,
                border = theme.cardBorder,
                highlight = theme.highlight,
                shadows = theme.shadows,
                clipContent = true,
            )
            .padding(1.dp),
    ) {
        Row {
            DisableSelection {
                BasicText(
                    numbers,
                    Modifier
                        .clearAndSetSemantics {}
                        .padding(start = 0.6f.rem, top = 1.1f.rem, end = 1.35f.rem, bottom = 1.1f.rem)
                        .widthIn(min = 1.15f.rem),
                    mono.copy(
                        color = theme.lineNumber,
                        textAlign = TextAlign.End,
                        fontStyle = style.fontStyle,
                    ),
                )
            }
            SidewaysScroll(Modifier.weight(1f), barColor = theme.scrollThumb) {
                BasicText(
                    text,
                    Modifier.padding(vertical = 1.1f.rem),
                    mono.copy(color = theme.code(CodeToken.FOREGROUND), fontStyle = style.fontStyle),
                    softWrap = false,
                )
            }
        }
        CopyButton(Modifier.align(Alignment.TopEnd)) {
            scope.launch {
                clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("", code.raw)))
            }
        }
    }
}

/** Shown on the desktop when the mouse is over the code. A finger does not hover. */
@Composable
private fun CopyButton(modifier: Modifier, onClick: () -> Unit) {
    val theme = LocalMarkdown.current.theme
    val ground = theme.strongSurface.compositeOver(theme.page)
    Box(
        modifier
            .size(COPY_BUTTON_SIZE)
            // Hides the first line up to the edge of the block, or its rest would stand beside the icon.
            .drawBehind {
                drawRect(
                    Brush.horizontalGradient(0f to ground.copy(alpha = 0f), 0.25f to ground),
                    Offset(0f, 1.1f.rem.toPx()),
                    Size(size.width, CODE_LINE_HEIGHT * theme.mono.fontSize.toPx()),
                )
            }
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = SharedCopy.shared.action.copyCode },
        contentAlignment = Alignment.Center,
    ) {
        Image(
            rememberVectorPainter(Icons.Rounded.ContentCopy),
            contentDescription = null,
            colorFilter = ColorFilter.tint(theme.secondaryText),
            modifier = Modifier.size(16.dp),
        )
    }
}

internal fun codeStyle(token: CodeToken, theme: MarkdownTheme): SpanStyle {
    val look = CodeLook.of(token)
    return SpanStyle(
        color = theme.code(token),
        fontWeight = if (look.bold) FontWeight.Bold else null,
        fontStyle = if (look.italic) FontStyle.Italic else null,
    )
}

@Composable
private fun MathBlock(math: Block.Math, style: TextStyle) {
    val markdown = LocalMarkdown.current
    val theme = markdown.theme
    val layout = remember(math.tex) { MathLayouts.of(math.tex, display = true) }
    SidewaysScroll(
        Modifier
            .fillMaxWidth()
            .cssBox(
                background = theme.surface,
                border = theme.cardBorder,
                highlight = theme.highlight,
                clipContent = true,
            )
            .padding(1.dp),
        barColor = theme.scrollThumb,
        centred = true,
    ) {
        val padding = Modifier.padding(horizontal = 1.2f.rem, vertical = 1f.rem)
        if (layout == null || markdown.mathFont == null) {
            InlineText(listOf(Inline.Code(math.tex)), style, padding)
        } else {
            val fontSize = with(LocalDensity.current) { 1.26f.remText.toDp() }
            Canvas(
                padding
                    .size(fontSize * layout.width, fontSize * (layout.ascent + layout.descent))
                    .semantics { contentDescription = math.tex },
            ) {
                val pixels = fontSize.toPx()
                drawFormula(layout, markdown.mathFont, Offset(0f, layout.ascent * pixels), pixels, style.color)
            }
        }
    }
}
