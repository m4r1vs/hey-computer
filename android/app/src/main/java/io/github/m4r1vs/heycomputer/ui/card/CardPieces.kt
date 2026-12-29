package io.github.m4r1vs.heycomputer.ui.card

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.background
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.KeyboardActionHandler
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.ParagraphStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextIndent
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.markdown.CodeToken
import io.github.m4r1vs.heycomputer.markdown.MarkdownTheme
import io.github.m4r1vs.heycomputer.markdown.SidewaysScroll
import io.github.m4r1vs.heycomputer.markdown.TabStops
import io.github.m4r1vs.heycomputer.markdown.codeStyle
import io.github.m4r1vs.heycomputer.markdown.rememberImage
import io.github.m4r1vs.heycomputer.markdown.rememberMarkdownTheme
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.WavyProgress
import io.github.m4r1vs.heycomputer.ui.composer.rememberTypedField
import io.github.m4r1vs.heycomputer.ui.theme.successColor
import io.github.m4r1vs.heycomputer.widget.Access
import io.github.m4r1vs.heycomputer.widget.Aspect
import io.github.m4r1vs.heycomputer.widget.CardNode
import io.github.m4r1vs.heycomputer.widget.CardState
import io.github.m4r1vs.heycomputer.widget.DiffLine
import io.github.m4r1vs.heycomputer.widget.DiffOp
import io.github.m4r1vs.heycomputer.widget.InputValue
import io.github.m4r1vs.heycomputer.widget.Run
import io.github.m4r1vs.heycomputer.widget.TextRole
import io.github.m4r1vs.heycomputer.widget.Tone
import io.github.m4r1vs.heycomputer.widget.fieldText

/** What stands for itself in a card. */
@Composable
internal fun CardPiece(node: CardNode, isInRow: Boolean) {
    when (node) {
        is CardNode.Text -> CardText(node, isInRow)
        is CardNode.Progress -> CardProgress(node)
        is CardNode.Image -> CardImage(node)
        is CardNode.Code -> Sheet(isInRow) { CodeLines(node.lines) }
        is CardNode.Diff -> Sheet(isInRow) { DiffLines(node.lines) }
        is CardNode.Count -> CountText(node)
        is CardNode.Field -> CardField(node)
        CardNode.Divider -> HorizontalDivider()
        is CardNode.Cover -> CoverView(node.cover, listOf(node.cover))
        is CardNode.Course -> CourseView(node, isInRow)
        is CardNode.Stepper -> LabeledStepper(node)
        is CardNode.Agenda -> AgendaView(node, isInRow)
        is CardNode.People -> PeopleView(node)
        // The plan has places of their own for these.
        is CardNode.Badge, is CardNode.Button, is CardNode.Choice, is CardNode.Disclosure, is CardNode.Grid,
        is CardNode.Item, is CardNode.Option, is CardNode.Pages, is CardNode.Row, is CardNode.Rows, is CardNode.Section,
        is CardNode.Slider, is CardNode.Split, is CardNode.Toggle, is CardNode.Unknown,
        -> Unit
    }
}

/** Without a heading to stand beside. */
@Composable
private fun LabeledStepper(stepper: CardNode.Stepper) {
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Text(stepper.label, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
        StepperView(stepper)
    }
}

@Composable
private fun CardText(text: CardNode.Text, isInRow: Boolean) {
    val type = MaterialTheme.typography
    val colors = MaterialTheme.colorScheme
    val plain = if (isInRow) type.bodyMedium else type.bodyLarge
    val isAside = text.role == TextRole.NOTE || text.role == TextRole.QUOTE
    val color = if (isAside) colors.onSurfaceVariant else colors.onSurface
    val style = when (text.role) {
        TextRole.LEAD -> if (isInRow) type.bodyMediumEmphasized else type.bodyLargeEmphasized
        TextRole.BODY -> plain
        TextRole.NOTE -> type.bodyMedium
        TextRole.QUOTE -> plain.copy(fontStyle = FontStyle.Italic)
    }
    if (text.role == TextRole.QUOTE) {
        Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            val bar = text.tone.color() ?: colors.onSurfaceVariant.copy(alpha = 0.4f)
            Box(Modifier.width(3.dp).fillMaxHeight().background(bar, CircleShape))
            Text(text.text, color = color, style = style)
        }
    } else if (text.tone.icon != null) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ToneIcon(text.tone, Modifier.padding(top = 2.dp), size = 18.dp)
            Text(text.text, color = color, style = style)
        }
    } else {
        Text(text.text, color = if (text.tone == Tone.ACCENT) colors.primary else color, style = style)
    }
}

/** Badges as words in one line. Pills would look like something to press. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun CardFacts(badges: List<CardNode.Badge>) {
    val style = MaterialTheme.typography.labelLarge
    val aside = MaterialTheme.colorScheme.onSurfaceVariant
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        val (plain, marked) = badges.partition { it.icon == null && it.tone == Tone.NEUTRAL }
        if (plain.isNotEmpty()) Text(plain.joinToString(" · ") { it.text }, color = aside, style = style)
        for (badge in marked) {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                val color = badge.tone.color() ?: aside
                (badge.icon?.image ?: badge.tone.icon)?.let { Icon(it, null, Modifier.height(16.dp), tint = color) }
                Text(badge.text, color = color, style = style)
            }
        }
    }
}

@Composable
private fun CardProgress(progress: CardNode.Progress) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        progress.label?.let {
            Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
        }
        val part = if (progress.max > 0) (progress.value.toDouble() / progress.max).toFloat().coerceIn(0f, 1f) else 0f
        WavyProgress(part, Modifier.fillMaxWidth())
    }
}

/** Its place is there from the beginning, so nothing moves when the image comes. Until then it says what it shows. */
@Composable
private fun CardImage(node: CardNode.Image) {
    val image = rememberImage(node.url)
    val place = when (node.aspect) {
        Aspect.SQUARE -> Modifier.widthIn(max = 420.dp).fillMaxWidth().aspectRatio(1f)
        Aspect.WIDE -> Modifier.widthIn(max = 560.dp).fillMaxWidth().aspectRatio(16f / 9f)
        Aspect.TALL -> Modifier.widthIn(max = 280.dp).fillMaxWidth().aspectRatio(3f / 4f)
    }
    val shape = RoundedCornerShape(20.dp)
    if (image != null) {
        Image(
            image.bitmap.asImageBitmap(),
            node.alt,
            place.clip(shape),
            contentScale = ContentScale.Crop,
        )
    } else {
        Surface(place, shape, LocalCard.current.container) {
            Box(Modifier.fillMaxSize().padding(16.dp), Alignment.Center) {
                Text(
                    node.alt,
                    textAlign = TextAlign.Center,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
    }
}

/** The container of code, unless it is in one already. */
@Composable
private fun Sheet(isInRow: Boolean, content: @Composable () -> Unit) {
    if (isInRow) {
        content()
    } else {
        Surface(Modifier.fillMaxWidth(), RoundedCornerShape(20.dp), LocalCard.current.container) {
            Box(Modifier.padding(16.dp)) { content() }
        }
    }
}

/** A text of thousands of lines is laid out as a whole, so long code is several. */
private const val CHUNK_LINES = 100

@Composable
private fun codeText(theme: MarkdownTheme): TextStyle =
    remember(theme) { theme.mono.copy(fontSize = 13.sp, lineHeight = 20.sp, color = theme.code(CodeToken.FOREGROUND)) }

@Composable
private fun CodeLines(lines: List<List<Run>>) {
    val theme = rememberMarkdownTheme()
    val style = codeText(theme)
    SidewaysScroll(Modifier.fillMaxWidth(), barColor = theme.scrollThumb) {
        Column {
            for (chunk in remember(lines) { lines.chunked(CHUNK_LINES) }) {
                val text = remember(chunk, theme) {
                    buildAnnotatedString {
                        chunk.forEachIndexed { index, line ->
                            if (index > 0) append('\n')
                            val tabs = TabStops()
                            for (run in line) withStyle(codeStyle(run.token, theme)) { append(tabs.expand(run.text)) }
                        }
                    }
                }
                Text(text, softWrap = false, style = style)
            }
        }
    }
}

/** Its lines wrap: most of what changes here is prose. */
@Composable
private fun DiffLines(lines: List<DiffLine>) {
    val theme = rememberMarkdownTheme()
    val style = codeText(theme)
    val hanging = ParagraphStyle(textIndent = TextIndent(firstLine = 0.sp, restLine = 16.sp))
    // Neighbours of one kind are one text, on one ground.
    val groups = remember(lines) {
        buildList<List<DiffLine>> {
            for (line in lines) {
                val last = lastOrNull()
                if (last != null && last.first().op == line.op && last.size < CHUNK_LINES) {
                    set(lastIndex, last + line)
                } else {
                    add(listOf(line))
                }
            }
        }
    }
    Column(Modifier.fillMaxWidth()) {
        for (group in groups) {
            val (sign, ground) = when (group.first().op) {
                DiffOp.SAME -> "  " to Color.Transparent
                DiffOp.DEL -> "− " to MaterialTheme.colorScheme.error.copy(alpha = 0.12f)
                DiffOp.ADD -> "+ " to successColor.copy(alpha = 0.14f)
            }
            val text = remember(group, theme, sign) {
                buildAnnotatedString {
                    for (line in group) {
                        withStyle(hanging) {
                            append(sign)
                            val tabs = TabStops()
                            for (run in line.runs) withStyle(codeStyle(run.token, theme)) { append(tabs.expand(run.text)) }
                        }
                    }
                }
            }
            Text(text, Modifier.fillMaxWidth().background(ground).padding(horizontal = 8.dp), style = style)
        }
    }
}

@Composable
private fun CardField(node: CardNode.Field) {
    val card = LocalCard.current
    val held = (card.value(node) as? InputValue.Text)?.text.orEmpty()
    if (card.state != CardState.LIVE) {
        val colors = MaterialTheme.colorScheme
        val type = MaterialTheme.typography
        Column {
            Text(node.label, color = colors.onSurfaceVariant, style = type.bodyMedium)
            Text(held.ifEmpty { "–" }, color = colors.onSurface, style = type.bodyLarge)
        }
        return
    }
    val field = rememberTypedField(held) { card.hold(node, InputValue.Text(it)) }
    val canSend = card.isReady(node) && field.text.isNotBlank()
    val send = {
        // The store may be one frame behind the field.
        card.hold(node, InputValue.Text(field.text.toString()))
        card.run(node)
    }
    OutlinedTextField(
        state = field,
        modifier = Modifier.fillMaxWidth(),
        enabled = card.canChange(node),
        label = { Text(node.label) },
        trailingIcon = if (node.action == null) {
            null
        } else {
            {
                TextButton(send, Modifier.padding(end = 4.dp), enabled = canSend) { Text(SharedCopy.shared.card.send) }
            }
        },
        inputTransformation = OneLine,
        keyboardOptions = KeyboardOptions(
            capitalization = KeyboardCapitalization.Sentences,
            imeAction = if (node.action == null) ImeAction.Done else ImeAction.Send,
        ),
        onKeyboardAction = if (node.action == null) null else KeyboardActionHandler { if (canSend) send() },
        lineLimits = TextFieldLineLimits.SingleLine,
        shape = RoundedCornerShape(16.dp),
    )
}

private val OneLine = InputTransformation {
    val typed = asCharSequence().toString()
    val line = fieldText(typed)
    if (line != typed) replace(0, length, line)
}
