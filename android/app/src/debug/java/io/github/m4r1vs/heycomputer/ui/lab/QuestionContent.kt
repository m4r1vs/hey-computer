package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.lerp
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
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import kotlin.math.roundToInt

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun QuestionContent(card: QuestionCard, onAnswer: (String) -> Unit, onTyping: (Boolean) -> Unit) {
    val question = card.question
    val color = MaterialTheme.colorScheme.onTertiaryContainer
    Column(Modifier.fillMaxWidth().padding(PADDING)) {
        Column(
            modifier = Modifier
                .arrives(card.headline)
                .padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 20.dp)
                .semantics { liveRegion = LiveRegionMode.Polite },
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = question.headline,
                style = if (question.isRoboto) MaterialTheme.typography.titleLargeEmphasized else LabType.headline,
                color = color,
                modifier = Modifier.semantics { heading() },
            )
            if (question.reason != null) {
                Text(question.reason, style = MaterialTheme.typography.bodyMedium, color = color)
            }
        }
        Box(Modifier.arrives(card.actions)) {
            if (question.isOpen) {
                OpenAnswer(card, onAnswer, onTyping)
            } else {
                YesOrNo(card, onAnswer)
            }
        }
    }
}

private fun Modifier.arrives(arrival: QuestionCard.Arrival) = graphicsLayer {
    alpha = arrival.alpha.value.coerceIn(0f, 1f)
    translationY = (1f - arrival.rise.value) * 14.dp.toPx()
}

/** Two buttons that share one width: the pressed one takes some from the other, and the chosen one all of it. */
@Composable
private fun YesOrNo(card: QuestionCard, onAnswer: (String) -> Unit) {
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
            enabled = card.takesAnswer,
            shape = RoundedCornerShape(lerp(BUTTON / 2, 16.dp, press()).coerceAtLeast(0.dp)),
            // The two colors of the card the other way round: `tertiary` can be as light as the card in the dark.
            color = lerp(colors.onTertiaryContainer.copy(alpha = 0.1f), colors.onTertiaryContainer, loud),
            contentColor = lerp(colors.onTertiaryContainer, colors.tertiaryContainer, loud),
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
            Choice("yes", words.yes, { yesPress.value }, onYes, isLoud = true)
            Choice("no", words.no, { noPress.value }, onNo, isLoud = false)
        },
        modifier = Modifier.fillMaxWidth(),
    ) { (yes, no), constraints ->
        val take = card.take.value.coerceIn(0f, 1f)
        val width = constraints.maxWidth
        val gap = 8.dp.toPx() * (1f - take)
        val shared = (YES_SHARE + 0.08f * yesPress.value - 0.1f * noPress.value).coerceIn(0f, 1f)
        val share = lerp(shared, if (card.answer == "no") 0f else 1f, take)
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
        if (isChosen) MorphingCheck({ card.check.value })
        Text(
            text = label,
            style = MaterialTheme.typography.titleMediumEmphasized,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** A short piece of the calm line, which bends into a check. */
@Composable
private fun MorphingCheck(progress: () -> Float) {
    val color = LocalContentColor.current
    val path = remember { Path() }
    Canvas(
        Modifier
            .layout { measurable, _ ->
                val size = 22.dp.roundToPx()
                val mark = measurable.measure(Constraints.fixed(size, size))
                val room = (progress() * 4f).coerceIn(0f, 1f)
                layout(((size + 10.dp.toPx()) * room).roundToInt(), size) { mark.place(0, 0) }
            },
    ) {
        // First the room, then the line, then the bend: never touching the label.
        val line = ((progress() - 0.12f) * 3f).coerceIn(0f, 1f)
        val bend = ((progress() - 0.4f) / 0.6f).coerceAtLeast(0f)
        fun at(flat: Offset, bent: Offset): Offset {
            val point = lerp(flat, bent, bend)
            return Offset(point.x * size.width * line, point.y * size.height)
        }
        if (line == 0f) return@Canvas
        val start = at(Offset(0.05f, 0.5f), Offset(0.12f, 0.54f))
        val knee = at(Offset(0.45f, 0.5f), Offset(0.40f, 0.82f))
        val end = at(Offset(0.95f, 0.5f), Offset(0.92f, 0.2f))
        path.rewind()
        path.moveTo(start.x, start.y)
        path.lineTo(knee.x, knee.y)
        path.lineTo(end.x, end.y)
        drawPath(path, color, style = Stroke(3.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
    }
}

/** A field with a button at its end, which takes the whole of it with the sent answer. */
@Composable
private fun OpenAnswer(card: QuestionCard, onAnswer: (String) -> Unit, onTyping: (Boolean) -> Unit) {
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
    val send = {
        focus.clearFocus()
        onAnswer(field.text.trim().toString())
    }

    Layout(
        content = {
            Surface(shape = RoundedCornerShape(BUTTON / 2), color = colors.surfaceBright) {
                BasicTextField(
                    state = field,
                    enabled = card.answer == null,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onSurface),
                    cursorBrush = SolidColor(colors.onSurface),
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                    lineLimits = TextFieldLineLimits.MultiLine(maxHeightInLines = 4),
                    modifier = Modifier.fillMaxWidth().onFocusChanged { onTyping(it.isFocused) },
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
                                    color = colors.onSurfaceVariant,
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
                enabled = hasText && card.takesAnswer,
                shape = RoundedCornerShape(lerp(BUTTON / 2, 14.dp, press.value).coerceAtLeast(0.dp)),
                color = lerp(colors.tertiaryContainer, colors.onTertiaryContainer, ready),
                contentColor = lerp(colors.onTertiaryContainer, colors.tertiaryContainer, ready),
                interactionSource = touch,
                modifier = Modifier
                    .focusProperties { canFocus = card.answer == null }
                    .semantics { role = Role.Button },
            ) {
                val isSent = card.answer != null
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.Send,
                        contentDescription = words.sendAnswer,
                        modifier = Modifier.size(22.dp).graphicsLayer {
                            alpha = (1f - 4f * card.take.value).coerceIn(0f, 1f)
                        },
                    )
                    if (isSent) {
                        Decision(
                            card = card,
                            label = card.answer.orEmpty(),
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
