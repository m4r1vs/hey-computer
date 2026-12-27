package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.coerceIn
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What is heard so far, and how loud it is from 0 to 1. */
class ComposerListening(
    val transcript: String,
    val level: () -> Float,
    val onStop: () -> Unit,
    val stopLabel: String = "Stop dictation",
    /** A tap on the transcript. */
    val onEdit: () -> Unit = onStop,
    /** The turning button got as far as from one of its points to the next. */
    val onBeat: () -> Unit = {},
)

/**
 * A running turn that can be cancelled, as soon as it [isReady]. The button turns along with it, but not while it
 * [isWaiting] for an answer: nothing goes on then.
 */
class ComposerCancel(val isReady: Boolean, val isWaiting: Boolean = false, val onCancel: () -> Unit)

/** While Computer works: what is sent then steers it at once. */
internal val NUDGE_PLACEHOLDER get() = "Nudge ${SharedCopy.shared.brand.ai}…"

/** Why a nudge that is written already cannot go. It is never the answer to a question that came meanwhile. */
internal const val ANSWER_FIRST = "Answer above first"
internal const val NO_CONNECTION = "No connection"

class ComposerNotice(val text: String, val isError: Boolean)

/**
 * The input bar of the whole app, whose shape says how it is used: a pill to speak to, and a softer
 * rectangle to write on. One button at its end turns into what can be done next, and what the bar does
 * comes from there: the color of the microphone fills it while it listens, and each sound runs around
 * its edge.
 *
 * Text that is too long to be beside the button gets the whole width above it. Text to send comes
 * first, so that a follow-up can be sent while a turn runs; Enter starts a new line.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun Composer(
    text: String,
    onTextChange: (String) -> Unit,
    placeholder: String,
    onSend: () -> Unit,
    onDictate: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** Whether text can go now. Unlike [enabled], it leaves the keyboard open. */
    canSend: Boolean = true,
    listening: ComposerListening? = null,
    cancel: ComposerCancel? = null,
    notice: ComposerNotice? = null,
    focusRequester: FocusRequester = remember { FocusRequester() },
    /** Where the writing goes on, in the root, for whoever watches it. Null while there is no field. */
    onCaret: ((Offset?) -> Unit)? = null,
) {
    val isListening = listening != null
    val action = composerAction(isListening, hasText = text.isNotBlank(), canCancel = cancel != null)
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme

    val keyboard = LocalSoftwareKeyboardController.current
    val edit by rememberUpdatedState {
        if (listening != null) {
            listening.onEdit()
        } else if (enabled) {
            focusRequester.requestFocus()
            keyboard?.show()
        }
    }

    val written = remember { WrittenText() }
    val bar = remember { ComposerMotion() }
    LaunchedEffect(bar) {
        launch { bar.followGoal(motion.defaultSpatialSpec()) }
        launch { bar.followDepartures(motion.slowEffectsSpec(), motion.fastSpatialSpec()) }
    }
    // What was said leaves as what was typed does if a turn started with it, and not if it was cancelled or
    // failed. Not in an effect: its layout is gone once the field is composed.
    val isRunning = cancel != null
    remember(isListening) { if (!isListening && isRunning && !bar.wasRunning) bar.holdText(written) }
    SideEffect { bar.wasRunning = isRunning }
    remember(isListening, text) { if (text.isBlank()) bar.departText() else bar.forgetText() }

    // The drop of the assistant flows into a pill, which has the focus already.
    var hasArrived by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(ARRIVAL_MS)
        hasArrived = true
    }
    var isFocused by remember { mutableStateOf(false) }
    val corner by animateFloatAsState(
        targetValue = if (isFocused && hasArrived) TYPING_CORNER.value else PILL_HEIGHT.value / 2,
        animationSpec = motion.defaultSpatialSpec(),
        label = "composerCorner",
    )
    LaunchedEffect(notice?.text, hasArrived) { if (notice != null && hasArrived) bar.shakeHead() }

    val voice = rememberVoiceEdge(listening?.level)
    val style = lineStyle()
    val shown = if (listening != null) heard(text, listening.transcript) else text
    // The newest word is a little wider than it will be.
    val measured = if (isListening) withNewestWord(shown) else AnnotatedString(shown)
    val measurer = rememberTextMeasurer(cacheSize = 2)

    Layout(
        modifier = modifier
            .fillMaxWidth()
            .graphicsLayer {
                translationX = bar.shake.value.dp.toPx()
                translationY = bar.recoil.value.dp.toPx()
                scaleX = 1f - bar.recoil.value * GIVES
                shadowElevation = 6.dp.toPx()
                shape = RoundedCornerShape(corner.dp.coerceIn(0.dp, PILL_HEIGHT / 2))
            }
            // The text takes up only a part of it.
            .pointerInput(Unit) { detectTapGestures { edit() } }
            .drawBehind {
                val middle = (PILL_HEIGHT / 2).toPx()
                with(voice) {
                    drawBar(
                        corner = corner.dp.toPx().coerceIn(0f, middle),
                        button = Offset(size.width - middle, size.height - middle),
                        resting = colors.surfaceContainerHighest,
                        listening = colors.primaryContainer,
                        edge = colors.primary,
                    )
                }
                with(bar) { drawDeparture(TEXT_INSET.toPx(), style.lineHeight.toPx() * MAX_LINES) }
            },
        content = {
            Box(
                Modifier.drawWithContent {
                    // The field still has it, but no longer the room for it.
                    if (bar.isWaiting) return@drawWithContent
                    val goal = bar.goal
                    if (goal?.isWrapped != true) return@drawWithContent drawContent()
                    // The bar has yet to grow around lines that were just added: they do not cover the button.
                    val room = bar.height(goal) - PILL_HEIGHT.toPx() - bar.textTop(goal)
                    val overhang = 4.dp.toPx()
                    clipRect(
                        left = -overhang,
                        top = -overhang,
                        right = size.width + overhang,
                        bottom = maxOf(room, style.lineHeight.toPx()) + overhang,
                    ) { this@drawWithContent.drawContent() }
                },
            ) {
                if (listening != null) {
                    Transcript(text, shown, style, onEdit = listening.onEdit, written)
                } else {
                    ComposerField(
                        text = text,
                        onTextChange = onTextChange,
                        placeholder = placeholder,
                        placeholderAlpha = { bar.placeholderAlpha },
                        style = style,
                        enabled = enabled,
                        focusRequester = focusRequester,
                        onFocus = { isFocused = it },
                        onCaret = onCaret,
                        written = written,
                    )
                }
            }
            Notice(notice)
            ComposerButton(
                action = action,
                enabled = when (action) {
                    ComposerAction.CANCEL -> cancel?.isReady == true
                    ComposerAction.STOP -> true
                    ComposerAction.SEND -> enabled && canSend
                    ComposerAction.DICTATE -> enabled
                },
                label = when (action) {
                    ComposerAction.DICTATE -> "Start dictation"
                    ComposerAction.STOP -> listening?.stopLabel.orEmpty()
                    ComposerAction.SEND -> "Send"
                    ComposerAction.CANCEL -> "Cancel request"
                },
                isStill = action == ComposerAction.CANCEL && cancel?.isWaiting == true,
                loudness = { voice.loudness },
                onStopBeat = listening?.onBeat ?: {},
                onClick = {
                    when (action) {
                        ComposerAction.DICTATE -> onDictate()
                        ComposerAction.STOP -> listening?.onStop?.invoke()
                        ComposerAction.SEND -> {
                            bar.holdText(written)
                            onSend()
                        }
                        ComposerAction.CANCEL -> cancel?.onCancel?.invoke()
                    }
                },
            )
        },
    ) { (field, note, button), constraints ->
        val width = constraints.maxWidth
        val inset = TEXT_INSET.roundToPx()
        val besideButton = (width - inset - (action.width + TEXT_GAP).roundToPx()).coerceAtLeast(0)
        // Asked for the one line only, whatever the bar looks like now: else it could go to and fro between both.
        val isWrapped = measurer.measure(measured, style, maxLines = 2, constraints = Constraints(maxWidth = besideButton))
            .lineCount > 1
        val textWidth = if (isWrapped) (width - 2 * inset).coerceAtLeast(0) else besideButton
        val placedText = field.measure(Constraints(minWidth = textWidth, maxWidth = textWidth))
        val placedNotice = note.measure(Constraints(maxWidth = besideButton))
        val placedButton = button.measure(Constraints())
        val goal = barGoal(
            row = PILL_HEIGHT.roundToPx(),
            line = style.lineHeight.roundToPx(),
            text = placedText.height,
            notice = if (notice != null) placedNotice.height else 0,
            gap = NOTICE_GAP.roundToPx(),
            isWrapped = isWrapped,
        )
        bar.goal = goal
        // Springs go beyond their end.
        val height = bar.height(goal).roundToInt().coerceAtLeast(PILL_HEIGHT.roundToPx())
        layout(width, height) {
            val top = bar.textTop(goal).roundToInt()
            placedText.place(inset, top)
            // In the middle of the row of the button, unless there is text.
            val row = height - (PILL_HEIGHT.roundToPx() + placedNotice.height) / 2
            placedNotice.place(inset, maxOf(row, top + placedText.height))
            placedButton.place(width - placedButton.width, height - placedButton.height)
        }
    }
}

/** One line, as large as the bar has room for, and the same for more, so that no word moves when it wraps. */
@Composable
private fun lineStyle(): TextStyle =
    MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 24.sp, letterSpacing = 0.sp)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Notice(notice: ComposerNotice?) {
    // The last one is still shown while it goes away.
    var shown by remember { mutableStateOf(notice) }
    if (notice != null) shown = notice
    val visible by animateFloatAsState(
        targetValue = if (notice != null) 1f else 0f,
        animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "composerNotice",
    )
    val isGone by remember { derivedStateOf { visible == 0f } }
    Box {
        val current = shown.takeIf { notice != null || !isGone } ?: return@Box
        Text(
            text = current.text,
            style = MaterialTheme.typography.bodyMedium,
            color = if (current.isError) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
            modifier = Modifier
                .semantics { liveRegion = LiveRegionMode.Polite }
                .graphicsLayer { alpha = visible.coerceIn(0f, 1f) },
        )
    }
}

/** With one line of text. */
internal val PILL_HEIGHT = 80.dp

/** Of the text and of the button in its bar. */
internal val BUTTON_INSET = 12.dp
private val TEXT_INSET = 24.dp
private val TEXT_GAP = 12.dp
private val NOTICE_GAP = 4.dp

/** That of the button to send, with its inset around it. */
private val TYPING_CORNER = 28.dp

/** How much narrower the bar gets for each dp it is pushed down. */
private const val GIVES = 0.002f

/** As long as the drop of the assistant needs to become the bar. */
private const val ARRIVAL_MS = 520L
