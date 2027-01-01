package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.theme.longQuestion
import io.github.m4r1vs.heycomputer.ui.theme.needsYou
import io.github.m4r1vs.heycomputer.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import kotlin.math.PI
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.currentCoroutineContext

/**
 * The question as a headline, and below it what it can be answered with. Where the room is short, as above
 * the keyboard, the question scrolls and the answer stays whole.
 */
@Composable
internal fun QuestionContent(card: QuestionCard, isEnabled: Boolean, hasField: Boolean, onAnswer: (String) -> Unit) {
    Layout(
        content = {
            Headline(card)
            Box(Modifier.arrives(card.actions)) {
                when (card.question.kind) {
                    QuestionKind.YES_NO -> YesOrNo(card, isEnabled, onAnswer)
                    QuestionKind.OPEN -> if (hasField) OpenAnswer(card, isEnabled, onAnswer) else WrittenAnswer(card)
                }
            }
            card.problem?.let { problem ->
                Problem(
                    text = problem,
                    modifier = Modifier
                        .graphicsLayer { alpha = (2f * card.trouble.value - 1f).coerceIn(0f, 1f) * card.actions.alpha.value }
                        .padding(bottom = 12.dp),
                )
            }
        },
        modifier = Modifier.fillMaxWidth().padding(PADDING),
    ) { parts, constraints ->
        val (question, actions) = parts
        val loose = constraints.copy(minHeight = 0)
        val answer = actions.measure(loose)
        val problem = parts.getOrNull(2)?.measure(loose)
        // It pushes the buttons down as it comes, so that the edge of the card never cuts them.
        val gap = ((problem?.height ?: 0) * card.trouble.value.coerceAtLeast(0f)).roundToInt()
        val below = answer.height + gap
        // A scrolling text has to be told an end, which a list does not have.
        val room = (loose.maxHeight - below).coerceIn(0, NO_LIMIT_PX)
        val above = question.measure(loose.copy(maxHeight = room))
        layout(constraints.maxWidth, above.height + below) {
            above.place(0, 0)
            problem?.place(0, above.height)
            answer.place(0, above.height + gap)
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Headline(card: QuestionCard) {
    val type = MaterialTheme.typography
    val question = card.question.question
    val scroll = rememberScrollState()
    Text(
        text = question,
        style = if (isTooLongForHeadline(question)) type.longQuestion else type.question,
        color = MaterialTheme.colorScheme.onNeedsYouContainer,
        modifier = Modifier
            .arrives(card.headline)
            .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
            .drawWithContent {
                drawContent()
                // There is more of it below.
                val soft = minOf(28.dp.toPx(), (scroll.maxValue - scroll.value).toFloat())
                if (soft > 0f) {
                    drawRect(
                        Brush.verticalGradient(listOf(Color.Black, Color.Transparent), size.height - soft, size.height),
                        blendMode = BlendMode.DstIn,
                    )
                }
            }
            .verticalScroll(scroll)
            .padding(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 18.dp)
            .semantics {
                heading()
                liveRegion = LiveRegionMode.Polite
            },
    )
}

@Composable
private fun Problem(text: String, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    Surface(modifier.fillMaxWidth(), RoundedCornerShape(20.dp), colors.errorContainer, colors.onErrorContainer) {
        Row(
            modifier = Modifier
                .padding(horizontal = 12.dp, vertical = 10.dp)
                .semantics { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(Icons.Rounded.ErrorOutline, contentDescription = null, Modifier.size(20.dp))
            Text(text, style = MaterialTheme.typography.bodyMedium, maxLines = 3, overflow = TextOverflow.Ellipsis)
        }
    }
}

private fun Modifier.arrives(arrival: QuestionCard.Arrival) = graphicsLayer {
    alpha = arrival.alpha.value.coerceIn(0f, 1f)
    translationY = (1f - arrival.rise.value) * 14.dp.toPx()
}

/** Two buttons that share one width: the pressed one takes some from the other, and the chosen one all of it. */
@Composable
private fun YesOrNo(card: QuestionCard, isEnabled: Boolean, onAnswer: (String) -> Unit) {
    val words = SharedCopy.shared.turn
    val colors = MaterialTheme.colorScheme
    val onYes = remember { MutableInteractionSource() }
    val onNo = remember { MutableInteractionSource() }
    val yesPress = pressOf(onYes)
    val noPress = pressOf(onNo)

    @Composable
    fun Choice(answer: String, label: String, press: () -> Float, touch: MutableInteractionSource, isLoud: Boolean) {
        val isChosen = card.answer == answer
        val isPassed = card.answer != null && !isChosen
        val take = card.take.value.coerceIn(0f, 1f)
        // Once it is the answer, also the quiet one is loud.
        val loud = if (isLoud) 1f else if (isChosen) take else 0f
        Surface(
            onClick = { onAnswer(answer) },
            enabled = isEnabled,
            shape = RoundedCornerShape(lerp(BUTTON / 2, 16.dp, press()).coerceAtLeast(0.dp)),
            // The two colors of the card the other way round: `needsYou` can be as light as the card in the dark.
            color = lerp(colors.onNeedsYouContainer.copy(alpha = QUIET), colors.onNeedsYouContainer, loud),
            contentColor = lerp(colors.onNeedsYouContainer, colors.needsYouContainer, loud),
            interactionSource = touch,
            modifier = Modifier
                .graphicsLayer { if (isPassed) alpha = (1f - 2.5f * take).coerceIn(0f, 1f) }
                .semantics { role = Role.Button },
        ) {
            Decision(card, label, isChosen)
        }
    }

    Layout(
        content = {
            // It can also be answered in other words, which come in the place of the loud one.
            val other = card.answer?.takeIf { it != YES && it != NO }
            Choice(other ?: YES, other ?: words.yes, { yesPress.value }, onYes, isLoud = true)
            Choice(NO, words.no, { noPress.value }, onNo, isLoud = false)
        },
        modifier = Modifier.fillMaxWidth(),
    ) { (yes, no), constraints ->
        val take = card.take.value.coerceIn(0f, 1f)
        val width = constraints.maxWidth
        val gap = 8.dp.toPx() * (1f - take)
        val shared = (YES_SHARE + 0.08f * yesPress.value - 0.1f * noPress.value).coerceIn(0f, 1f)
        val share = lerp(shared, if (card.answer == NO) 0f else 1f, take)
        val yesWidth = ((width - gap) * share).roundToInt().coerceIn(0, width)
        val noWidth = (width - gap - yesWidth).roundToInt().coerceAtLeast(0)
        val height = BUTTON.roundToPx()
        val left = yes.measure(Constraints.fixed(yesWidth, height))
        val right = no.measure(Constraints.fixed(noWidth, height))
        layout(width, height) {
            left.place(0, 0)
            right.place(width - noWidth, 0)
        }
    }
}

@Composable
private fun pressOf(touch: MutableInteractionSource) = touch.collectIsPressedAsState().let { pressed ->
    animateFloatAsState(
        if (pressed.value) 1f else 0f,
        MaterialTheme.motionScheme.fastSpatialSpec(),
        label = "press",
    )
}

/** The label of a button, and in front of it the check once this is the answer. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Decision(card: QuestionCard, label: String, isChosen: Boolean, modifier: Modifier = Modifier) {
    Row(
        modifier = modifier.fillMaxSize(),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (isChosen) WaitingCheck(card)
        Text(
            text = label,
            style = MaterialTheme.typography.titleMediumEmphasized,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** A short piece of the wave while the answer is on its way, which bends into a check once it arrived. */
@Composable
private fun WaitingCheck(card: QuestionCard) {
    val color = LocalContentColor.current
    val path = remember { Path() }
    var seconds by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(card) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        val start = withInfiniteAnimationFrameMillis { it }
        while (card.check.value < 1f) withInfiniteAnimationFrameMillis { seconds = (it - start) / 1000f }
    }
    Canvas(
        Modifier
            .layout { measurable, _ ->
                val size = 22.dp.roundToPx()
                val mark = measurable.measure(Constraints.fixed(size, size))
                val room = maxOf(card.wait.value, card.check.value * 4f).coerceIn(0f, 1f)
                layout(((size + 10.dp.toPx()) * room).roundToInt(), size) { mark.place(0, 0) }
            },
    ) {
        val check = card.check.value
        // First the room, then the line, then the bend: never touching the label.
        val line = maxOf((card.wait.value - 0.4f) / 0.6f, (check - 0.12f) * 3f).coerceIn(0f, 1f)
        if (line == 0f) return@Canvas
        val bend = lerp(((check - 0.4f) / 0.6f).coerceAtLeast(0f), check, card.wait.value.coerceIn(0f, 1f))
        val swell = 3.dp.toPx() * card.wait.value * (1f - 3f * check).coerceAtLeast(0f)

        fun at(flat: Offset, bent: Offset): Offset {
            val point = lerp(flat, bent, bend)
            return Offset(point.x * size.width * line, point.y * size.height)
        }

        val start = at(Offset(0.05f, 0.5f), Offset(0.12f, 0.54f))
        val knee = at(Offset(0.45f, 0.5f), Offset(0.40f, 0.82f))
        val end = at(Offset(0.95f, 0.5f), Offset(0.92f, 0.2f))
        path.rewind()
        path.moveTo(start.x, start.y + swell * ripple(0f, seconds))
        for (i in 1..2 * CUTS) {
            val part = i.toFloat() / CUTS
            val point = if (part <= 1f) lerp(start, knee, part) else lerp(knee, end, part - 1f)
            path.lineTo(point.x, point.y + swell * ripple(point.x / size.width, seconds))
        }
        drawPath(path, color, style = Stroke(3.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

private fun ripple(x: Float, seconds: Float) = sin(2 * PI.toFloat() * (1.2f * x - 1.4f * seconds))

/** Written in the input bar. There is nothing here before it was sent. */
@Composable
private fun WrittenAnswer(card: QuestionCard) {
    val answer = card.answer ?: return
    val colors = MaterialTheme.colorScheme
    Surface(
        shape = RoundedCornerShape(BUTTON / 2),
        color = colors.onNeedsYouContainer,
        contentColor = colors.needsYouContainer,
        modifier = Modifier
            .fillMaxWidth()
            .graphicsLayer { alpha = (2.5f * card.take.value - 1f).coerceIn(0f, 1f) }
            .layout { measurable, constraints ->
                val height = BUTTON.roundToPx()
                val button = measurable.measure(constraints.copy(minHeight = height, maxHeight = height))
                layout(button.width, (height * card.take.value.coerceIn(0f, 1f)).roundToInt()) { button.place(0, 0) }
            },
    ) {
        Decision(card, answer, isChosen = true, Modifier.padding(horizontal = 20.dp))
    }
}

/** A field with a button at its end, which takes the whole of it with the sent answer. */
@Composable
private fun OpenAnswer(card: QuestionCard, isEnabled: Boolean, onAnswer: (String) -> Unit) {
    val words = SharedCopy.shared.turn
    val colors = MaterialTheme.colorScheme
    val field = rememberTextFieldState()
    val focus = LocalFocusManager.current
    val touch = remember { MutableInteractionSource() }
    val press = pressOf(touch)
    val hasText = field.text.isNotBlank()
    val ready by animateFloatAsState(
        if (hasText) 1f else 0f,
        MaterialTheme.motionScheme.fastEffectsSpec(),
        label = "ready",
    )
    val ink = colors.onNeedsYouContainer
    val send = {
        if (hasText && isEnabled) {
            focus.clearFocus()
            onAnswer(field.text.trim().toString())
        }
    }

    Layout(
        content = {
            // The colors of the two buttons above: the field is the quiet one, sending the loud one.
            Surface(
                modifier = Modifier.animateContentSize(MaterialTheme.motionScheme.defaultSpatialSpec()),
                shape = RoundedCornerShape(BUTTON / 2),
                color = ink.copy(alpha = QUIET),
            ) {
                BasicTextField(
                    state = field,
                    enabled = card.answer == null,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(color = ink),
                    cursorBrush = SolidColor(ink),
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.Sentences,
                        imeAction = ImeAction.Send,
                    ),
                    onKeyboardAction = { send() },
                    lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 4),
                    modifier = Modifier.fillMaxWidth(),
                    decorator = { content ->
                        Box(
                            modifier = Modifier
                                .heightIn(min = BUTTON)
                                .padding(start = 20.dp, end = BUTTON + 4.dp, top = 12.dp, bottom = 12.dp),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            if (field.text.isEmpty()) {
                                Text(
                                    text = words.answerHint,
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = ink.copy(alpha = 0.75f),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            Box(
                                Modifier.graphicsLayer {
                                    // The same words are about to be in the button.
                                    if (card.answer != null) alpha = (1f - 3f * card.take.value).coerceIn(0f, 1f)
                                },
                            ) { content() }
                        }
                    },
                )
            }
            Surface(
                onClick = send,
                enabled = hasText && isEnabled,
                shape = RoundedCornerShape(lerp(BUTTON / 2, 14.dp, press.value).coerceAtLeast(0.dp)),
                color = lerp(ink.copy(alpha = QUIET), ink, ready),
                contentColor = lerp(ink.copy(alpha = 0.6f), colors.needsYouContainer, ready),
                interactionSource = touch,
                modifier = Modifier
                    .focusProperties { canFocus = card.answer == null }
                    .semantics { role = Role.Button },
            ) {
                Box(contentAlignment = Alignment.Center) {
                    if (card.take.value < 0.5f) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.Send,
                            contentDescription = words.sendAnswer,
                            modifier = Modifier.size(22.dp).graphicsLayer {
                                alpha = (1f - 4f * card.take.value).coerceIn(0f, 1f)
                            },
                        )
                    }
                    card.answer?.let { answer ->
                        Decision(
                            card = card,
                            label = answer,
                            isChosen = true,
                            modifier = Modifier
                                .padding(horizontal = 20.dp)
                                .graphicsLayer { alpha = (2.5f * card.take.value - 1f).coerceIn(0f, 1f) },
                        )
                    }
                }
            }
        },
        modifier = Modifier.fillMaxWidth(),
    ) { (text, button), constraints ->
        val take = card.take.value.coerceIn(0f, 1f)
        val area = text.measure(Constraints.fixedWidth(constraints.maxWidth))
        val inset = 4.dp.toPx() * (1f - take)
        val small = BUTTON.toPx() - 8.dp.toPx()
        val round = button.measure(
            Constraints.fixed(
                lerp(small, area.width.toFloat(), take).roundToInt(),
                lerp(small, area.height.toFloat(), take).roundToInt(),
            ),
        )
        layout(area.width, area.height) {
            area.place(0, 0)
            round.place(
                (area.width - inset - round.width).roundToInt(),
                (area.height - inset - round.height).roundToInt(),
            )
        }
    }
}

private fun lerp(from: Dp, to: Dp, part: Float): Dp = from + (to - from) * part

private val PADDING = 12.dp
private val BUTTON = 56.dp
private const val YES_SHARE = 0.68f
private const val QUIET = 0.1f
private const val CUTS = 8
private const val NO_LIMIT_PX = 1 shl 15
