package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.question
import kotlin.math.roundToInt
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What is heard so far, and how loud it is from 0 to 1. */
class ComposerListening(
    val transcript: String,
    val level: () -> Float,
    val onStop: () -> Unit,
    val stopLabel: String = SharedCopy.shared.composer.stopDictating,
    /** A tap on the transcript. */
    val onEdit: () -> Unit = onStop,
    /** The turning button got as far as from one of its points to the next. */
    val onBeat: () -> Unit = {},
)

/**
 * A running turn that can be cancelled, as soon as it [isReady]. The button turns along with it, but not while it
 * [isWaiting] for an answer: nothing goes on then.
 */
class ComposerCancel(
    val isReady: Boolean,
    val isWaiting: Boolean = false,
    /** The button of the app, with a square. The one of the overlay is a cross. */
    val isStop: Boolean = false,
    val onCancel: () -> Unit,
)

/** While Computer works: what is sent then steers it at once. */
internal val NUDGE_PLACEHOLDER get() = "Nudge ${SharedCopy.shared.brand.ai}…"

/** Why a nudge that is written already cannot go. It is never the answer to a question that came meanwhile. */
internal const val ANSWER_FIRST = "Answer above first"

/**
 * The input bar of the whole app: a floating pill, and one button that turns into what can be done next.
 * What the bar does comes from there: a color fills it while it listens, and each sound runs around its
 * edge. A [notice] is said above it. The [changes] that go along with the text are in it, above the text.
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
    /** What becomes of text that goes: [ComposerAction.SEND], [ComposerAction.QUEUE] or [ComposerAction.ANSWER]. */
    sendAs: ComposerAction = ComposerAction.SEND,
    listening: ComposerListening? = null,
    cancel: ComposerCancel? = null,
    notice: ComposerNotice? = null,
    changes: ComposerChanges? = null,
    /** How much higher the bar is with them. */
    onChangesHeight: (Dp) -> Unit = {},
    focusRequester: FocusRequester = remember { FocusRequester() },
    /** Where the writing goes on, in the root, for whoever watches it. Null while there is no field. */
    onCaret: ((Offset?) -> Unit)? = null,
    /** Of the bar itself, without the notice above it. */
    barModifier: Modifier = Modifier,
    /** Where the middle of someone is who stands on the bar and says the notice, from its start. */
    speaker: Dp? = null,
) {
    val isListening = listening != null
    val action = composerAction(
        isListening = isListening,
        hasText = text.isNotBlank(),
        sendAs = sendAs,
        cancelAs = cancel?.let { if (it.isStop) ComposerAction.STOP else ComposerAction.CANCEL },
    )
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
        launch { bar.followChanges(motion.defaultSpatialSpec()) }
        launch { bar.followDepartures(motion.slowEffectsSpec(), motion.fastSpatialSpec()) }
    }
    // What was said leaves as what was typed does if a turn started with it, and not if it was cancelled or
    // failed. Not in an effect: its layout is gone once the field is composed.
    val isRunning = cancel != null
    remember(isListening) { if (!isListening && isRunning && !bar.wasRunning) bar.holdText(written) }
    SideEffect { bar.wasRunning = isRunning }
    remember(isListening, text) { if (text.isBlank()) bar.departText() else bar.forgetText() }

    // The drop of the assistant is on its way here at first.
    var hasArrived by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(ARRIVAL_MS)
        hasArrived = true
    }
    LaunchedEffect(notice?.text, hasArrived) { if (notice != null && hasArrived) bar.shakeHead() }

    val row = rememberChangesRow(changes.takeIf { hasArrived })
    val reportChanges by rememberUpdatedState(onChangesHeight)
    DisposableEffect(Unit) { onDispose { reportChanges(0.dp) } }

    val voice = rememberVoiceEdge(listening?.level)
    val shown = if (listening != null) heard(text, listening.transcript) else text
    // The newest word is a little wider than it will be.
    val measured = if (isListening) withNewestWord(shown) else AnnotatedString(shown)

    Column(modifier.fillMaxWidth()) {
        Notice(notice.takeIf { hasArrived }, speaker)
        BoxWithConstraints(barModifier.fillMaxWidth()) {
            val isWrapped = wrapsWithin(maxWidth - TEXT_INSET - BUTTON_INSET - BUTTON_SIZE - TEXT_GAP, measured)
            var chipOnly by remember { mutableIntStateOf(0) }
            val style = if (isWrapped) wrappedStyle() else lineStyle()
            Layout(
                modifier = Modifier
                    .fillMaxWidth()
                    .graphicsLayer {
                        translationX = bar.shake.value.dp.toPx()
                        translationY = bar.recoil.value.dp.toPx()
                        scaleX = 1f - bar.recoil.value * GIVES
                        shadowElevation = 6.dp.toPx()
                        shape = RoundedCornerShape(PILL_HEIGHT / 2)
                    }
                    // The text takes up only a part of it.
                    .pointerInput(Unit) { detectTapGestures { edit() } }
                    .drawBehind {
                        val middle = (PILL_HEIGHT / 2).toPx()
                        with(voice) {
                            drawBar(
                                corner = middle,
                                button = Offset(size.width - middle, size.height - middle),
                                resting = colors.surfaceContainerHighest,
                                listening = colors.listeningBar,
                                edge = colors.primary,
                            )
                        }
                        with(bar) { drawDeparture() }
                    },
                content = {
                    ChangesChip(row, start = TEXT_INSET, end = TEXT_GAP)
                    ChangesLines(row, TEXT_INSET, room = { bar.changesSeen - chipOnly })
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
                                onCaret = onCaret,
                                written = written,
                            )
                        }
                    }
                    ComposerButton(
                        action = action,
                        enabled = when (action) {
                            ComposerAction.STOP, ComposerAction.CANCEL -> cancel?.isReady == true
                            ComposerAction.HEARD -> true
                            ComposerAction.SEND, ComposerAction.QUEUE, ComposerAction.ANSWER -> enabled && canSend
                            ComposerAction.DICTATE -> enabled
                        },
                        label = when (action) {
                            ComposerAction.DICTATE -> SharedCopy.shared.composer.dictate
                            ComposerAction.HEARD -> listening?.stopLabel.orEmpty()
                            ComposerAction.SEND -> SharedCopy.shared.composer.send
                            ComposerAction.QUEUE -> SharedCopy.shared.composer.queue
                            ComposerAction.ANSWER -> SharedCopy.shared.turn.sendAnswer
                            ComposerAction.STOP, ComposerAction.CANCEL -> SharedCopy.shared.composer.stop
                        },
                        isStill = action != ComposerAction.HEARD && cancel?.isWaiting == true,
                        loudness = { voice.loudness },
                        onStopBeat = listening?.onBeat ?: {},
                        onClick = {
                            when (action) {
                                ComposerAction.DICTATE -> onDictate()
                                ComposerAction.HEARD -> listening?.onStop?.invoke()
                                ComposerAction.SEND, ComposerAction.QUEUE, ComposerAction.ANSWER -> {
                                    bar.holdText(written)
                                    onSend()
                                }
                                ComposerAction.STOP, ComposerAction.CANCEL -> cancel?.onCancel?.invoke()
                            }
                        },
                    )
                },
            ) { (chip, lines, field, button), constraints ->
                val width = constraints.maxWidth
                val inset = TEXT_INSET.roundToPx()
                val fromEnd = (BUTTON_INSET + BUTTON_SIZE).roundToPx()
                val pill = PILL_HEIGHT.roundToPx()
                val shared = SHARED.roundToPx()
                val gap = TEXT_GAP.roundToPx()
                // The text begins where that ends if it is beside the chip.
                val chipWidth = chip.maxIntrinsicWidth(Constraints.Infinity)
                chipOnly = changesHeight(chip.maxIntrinsicHeight(width), 0, shared)
                val line = style.lineHeight.toPx()
                val room = constraints.barRoom(
                    row = pill,
                    inset = inset,
                    line = line,
                    chip = chipOnly,
                    isChipShown = row.isShown,
                    fitsBeside = width - chipWidth - fromEnd - gap >= LEAST_TEXT.roundToPx(),
                    shared = shared,
                    isWrapped = isWrapped,
                )
                val isBeside = room.chip == ChipPlace.BESIDE
                val placedChip = chip.measure(Constraints(maxWidth = if (isBeside) chipWidth else width))

                val start = if (isBeside && row.isShown) chipWidth else inset
                val end = if (room.isWrapped) inset else fromEnd + gap
                val textWidth = (width - start - end).coerceAtLeast(0)
                val placedText = field.measure(Constraints(textWidth, textWidth, maxHeight = room.text))
                val placedButton = button.measure(Constraints())
                val goal = barGoal(pill, placedText.height, inset, room.isWrapped)
                bar.goal = goal
                bar.textLeft = start
                bar.textHeight = placedText.height

                // The text and the button come first.
                val linesHeight = constraints.listRoom(goal.height + chipOnly, line)
                val placedLines = lines.measure(Constraints(maxWidth = width, maxHeight = linesHeight))
                bar.changesGoal = when {
                    !row.isShown || room.chip != ChipPlace.ABOVE -> 0
                    row.isOpen -> changesHeight(placedChip.height, placedLines.height, shared)
                    else -> chipOnly
                }
                val above = bar.changesHeight.coerceAtMost(constraints.roomAbove(goal.height))
                bar.changesSeen = above
                reportChanges(above.toDp())
                // Springs go beyond their end, and the bar can be on its way from more lines than there is room for.
                val plain = bar.height(goal).roundToInt()
                    .coerceAtMost(constraints.roomAbove(above)).coerceAtLeast(pill)

                layout(width, plain + above) {
                    val height = plain + above
                    when (room.chip) {
                        ChipPlace.ABOVE -> {
                            // It can be touched a little into the room of the text.
                            placedChip.place(0, 0, zIndex = 1f)
                            placedLines.place(0, placedChip.height)
                        }
                        ChipPlace.BESIDE ->
                            placedChip.place(0, (height - placedChip.height - CHIP_TOP.roundToPx()) / 2, zIndex = 1f)
                        ChipPlace.NONE -> Unit
                    }
                    placedText.place(start, above + bar.textTop(goal).roundToInt())
                    placedButton.place(width - fromEnd, height - fromEnd)
                }
            }
        }
    }
}

/** One line, as large as the bar has room for. */
@Composable
private fun lineStyle(): TextStyle =
    MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 24.sp, letterSpacing = 0.sp)

@Composable
private fun wrappedStyle(): TextStyle =
    MaterialTheme.typography.bodyLarge.copy(fontSize = 16.sp, lineHeight = 20.sp, letterSpacing = 0.sp)

/** Asked for the one line only, whatever the bar looks like now: else it could go to and fro between both. */
@Composable
private fun wrapsWithin(width: Dp, text: AnnotatedString): Boolean {
    val measurer = rememberTextMeasurer(cacheSize = 1)
    val style = lineStyle()
    val widthPx = with(LocalDensity.current) { width.roundToPx() }.coerceAtLeast(0)
    return remember(measurer, style, widthPx, text) {
        measurer.measure(text, style, maxLines = 2, constraints = Constraints(maxWidth = widthPx)).lineCount > 1
    }
}

/**
 * The bar while it listens. Mixed from the color that the voice is drawn in, and not one of the roles for
 * it: some palettes make those the same, and nothing would be seen of the voice.
 */
private val ColorScheme.listeningBar: Color get() = lerp(surfaceContainerHighest, primary, 0.2f)

/** With one line of text. */
internal val PILL_HEIGHT = 80.dp

private val BUTTON_INSET = (PILL_HEIGHT - BUTTON_SIZE) / 2
private val TEXT_INSET = 24.dp
private val TEXT_GAP = 12.dp

/** Beside the chip. With less than that, the text goes before it. */
private val LEAST_TEXT = 96.dp

/** The chip and a line of text need no more than 16 dp between them. */
private val SHARED = 20.dp

/** How much narrower the bar gets for each dp it is pushed down. */
private const val GIVES = 0.002f

/** As long as the drop of the assistant needs to become the bar. */
private const val ARRIVAL_MS = 520L
