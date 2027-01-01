package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.progressSemantics
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.data.ClearedQuestion
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.collectLatest

/**
 * Shows that a turn is running: a shape rolls to and fro on a wave, which is highest around it, and
 * keeps changing into other shapes. It jumps at each new [step].
 *
 * Both can be felt while it [isThinking], and not while there is an answer to read or to give.
 *
 * When Computer has a [question], the water calms down and the shape grows into its card. The card holds
 * on to an answer until the server took it, so [isSubmitting] has to follow [onAnswer] at once, and the
 * question has to go once it is answered. Where neither happens the answer comes back, with the [error].
 * [onAnswered] is for an answer that was given here and has been confirmed. If the question was [cleared] with
 * another one, that one was faster, and nothing is confirmed.
 */
@Composable
fun ThinkingWave(
    step: Any?,
    isThinking: Boolean,
    haptics: HapticsPlayer,
    modifier: Modifier = Modifier,
    question: PendingQuestion? = null,
    isSubmitting: Boolean = false,
    error: String? = null,
    cleared: ClearedQuestion? = null,
    onAnswer: (String) -> Unit = {},
    onAnswered: (question: String, answer: String) -> Unit = { _, _ -> },
    /** What was sent as the answer from elsewhere, with [onAnswer] or not. */
    writtenAnswer: String? = null,
    /** False if an answer is written elsewhere. */
    hasField: Boolean = true,
    cardCorner: Dp = 40.dp,
    /** How much further in than the card the wave starts and ends. */
    waveInset: Dp = 0.dp,
    /** The shape, if it is not always in here. */
    swimmer: WaveSwimmer? = null,
) {
    val scope = rememberCoroutineScope()
    val motion = MaterialTheme.motionScheme
    val stage = remember { QuestionStage(scope, motion, question, error.takeUnless { isSubmitting }) }
    SideEffect {
        stage.onAnswer = onAnswer
        stage.onAnswered = onAnswered
        stage.play = haptics::play
        stage.error = error
    }
    LaunchedEffect(stage, question, isSubmitting, cleared) {
        // Else the question would go without a word.
        writtenAnswer?.let(stage::answered)
        stage.see(question, isSubmitting, cleared)
    }

    val clock = remember { WaveClock() }
    val onBeat by rememberUpdatedState { if (isThinking) haptics.play(HapticCue.THINKING_BEAT) }
    LaunchedEffect(stage) {
        // It stands still for those who switched animations off.
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        // No frames while there is only a question to read.
        snapshotFlow { stage.pace.value != 0f || stage.swell.value != 0f }.collectLatest { isAwake ->
            if (!isAwake) return@collectLatest
            var last = withInfiniteAnimationFrameMillis { it }
            while (true) {
                withInfiniteAnimationFrameMillis {
                    if (clock.advance((it - last).toFloat(), stage.pace.value.coerceAtLeast(0f))) onBeat()
                    last = it
                }
            }
        }
    }
    LaunchedEffect(step) {
        if (step == null) return@LaunchedEffect
        val isMoving = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        if (isThinking && isMoving) haptics.play(HapticCue.THINKING_STEP)
        stage.hop()
    }

    val colors = MaterialTheme.colorScheme
    val outline = remember { Path() }
    val wave = remember { Path() }
    val card = stage.card
    val hasBody = swimmer == null || swimmer.isIn || card != null
    // The water opens for the shape.
    val opened by animateFloatAsState(if (hasBody) 1f else 0f, motion.fastSpatialSpec(), label = "waveOpened")
    DisposableEffect(swimmer) { onDispose { swimmer?.dryUp(stage) } }

    Box(
        modifier
            .fillMaxWidth()
            .then(if (card == null) Modifier.progressSemantics() else Modifier)
            .then(if (swimmer == null) Modifier else Modifier.onPlaced { swimmer.enter(stage, it, stage::splash) })
            .drawWithContent {
                val tint = stage.tint.value.coerceIn(0f, 1f)
                val radius = Look.radius.dp.toPx()
                val inset = waveInset.toPx()
                val x = inset + radius + (size.width - 2 * (inset + radius)) * clock.place
                val water = Water(
                    start = inset,
                    end = size.width - inset,
                    middle = Look.height.dp.toPx() * Look.middle,
                    center = x,
                    amplitude = Look.amplitude.dp.toPx() * stage.swell.value.coerceAtLeast(0f),
                    length = Look.length.dp.toPx(),
                    reach = Look.reach.dp.toPx(),
                    phase = clock.phase,
                    step = 3.dp.toPx(),
                )

                val wide = stage.width.value
                val tall = stage.height.value
                // On its way back the spring goes a little beyond the shape: it is squeezed and comes back.
                val body = radius * (1f + 4f * minOf(wide, tall, 0f))
                val y = water.height(x) - stage.hop.value * Look.jump.height.dp.toPx()
                val bounds = Rect(
                    left = lerp(x - body, 0f, wide.coerceAtLeast(0f)),
                    right = lerp(x + body, size.width, wide.coerceAtLeast(0f)),
                    top = lerp(y - body, 0f, tall.coerceAtLeast(0f)),
                    bottom = lerp(y + body, stage.cardHeight.toFloat(), tall.coerceAtLeast(0f)),
                )

                swimmer?.at = bounds.center

                // The card pushes the line aside: there is no moment at which it has to be hidden.
                val gap = Look.gap.dp.toPx()
                val line = Look.line.dp.toPx()
                val calm = colors.secondaryContainer
                val crest = lerp(colors.primary, calm, 1f - stage.swell.value.coerceIn(0f, 1f))
                wave.rewind()
                water.trace(wave, inset + line / 2, lerp(x, bounds.left - gap, opened))
                water.trace(wave, lerp(x, bounds.right + gap, opened), size.width - inset - line / 2)
                val fade = (size.width - 2 * inset) * Look.fade
                drawPath(
                    path = wave,
                    brush = Brush.horizontalGradient(listOf(calm, crest, calm), startX = x - fade, endX = x + fade),
                    style = Stroke(line, cap = StrokeCap.Round, join = StrokeJoin.Round),
                )

                drawSpray(stage.spray.value, Offset(stage.sprayAt * size.width, water.height(stage.sprayAt * size.width)), crest)
                stage.shapeAt = x / size.width
                if (!hasBody) return@drawWithContent
                bounds.traceBody(
                    path = outline,
                    corner = cardCorner.toPx(),
                    grown = minOf(wide, tall).coerceIn(0f, 1f),
                    lobes = clock.lobes,
                    // As far as a wheel turns on that way.
                    turn = x / radius,
                )
                drawPath(outline, lerp(colors.primary, colors.needsYouContainer, tint))
                if (stage.card != null) clipPath(outline) { this@drawWithContent.drawContent() }
            }
            .layout { measurable, constraints ->
                // The content is where it will be from the first frame on, so it can also be hit there.
                val content = measurable.measure(constraints)
                if (stage.card != null) {
                    stage.cardHeight = lerp(stage.heightBefore, content.height, stage.swap.value)
                }
                val flat = Look.height.dp.roundToPx()
                val height = lerp(flat.toFloat(), stage.cardHeight.toFloat(), stage.height.value).toInt()
                layout(content.width, height.coerceAtLeast(flat).coerceAtMost(constraints.maxHeight)) {
                    content.place(0, 0)
                }
            },
    ) {
        if (card != null) {
            // What was typed is kept under this key, also by an activity that is created anew.
            key(card.question.askedAtMs, card.question.question) {
                QuestionContent(
                    card = card,
                    isEnabled = card.takesAnswer && !stage.isSubmitting,
                    hasField = hasField,
                    onAnswer = stage::answer,
                )
            }
        }
    }
}

/** Drops that fly up at [from], where something fell into the water, and are gone at 1. */
private fun DrawScope.drawSpray(flown: Float, from: Offset, color: Color) {
    if (flown >= 1f) return
    for ((index, drop) in Spray.withIndex()) {
        val (aside, high) = drop
        val fall = 4f * flown * (1f - flown)
        drawCircle(
            color = color,
            radius = (if (index % 2 == 0) 2.6f else 1.8f).dp.toPx() * (1f - flown * flown),
            center = from + Offset(aside.dp.toPx() * flown, -high.dp.toPx() * fall),
        )
    }
}

/** How far each drop gets to the side, and how high. */
private val Spray = listOf(-34f to 15f, -19f to 25f, -7f to 18f, 9f to 27f, 22f to 19f, 36f to 13f)

/** Where the wave and its shape are. It can slow down and speed up without a jump, unlike a function of the time. */
private class WaveClock {
    private val lobe = Lobes()
    private var crossing by mutableFloatStateOf(Look.startMs.toFloat() / Look.crossingMs)
    private var beat by mutableFloatStateOf(Look.startMs.toFloat() / Look.shapeMs)
    var phase by mutableFloatStateOf(Look.startMs.toFloat() / Look.waveMs)
        private set

    /** From one end to the other, slower at the ends, where it turns around. */
    val place: Float get() = (1f - cos(PI.toFloat() * crossing)) / 2f

    val lobes: (turn: Float) -> Float
        get() {
            val change = (beat % 1f * Look.shapeMs / Look.changeMs).coerceAtMost(1f)
            return lobe.at(beat.toInt(), FastOutSlowInEasing.transform(change))
        }

    /** Whether this is the first frame of the next shape. */
    fun advance(millis: Float, pace: Float): Boolean {
        val before = beat.toInt()
        crossing += millis * pace / Look.crossingMs
        beat += millis * pace / Look.shapeMs
        // The water goes on while it calms down.
        phase += millis / Look.waveMs
        return beat.toInt() == before + 1
    }
}

/** The water at one moment: its height at each place, highest around [center]. */
private class Water(
    private val start: Float,
    private val end: Float,
    private val middle: Float,
    private val center: Float,
    private val amplitude: Float,
    private val length: Float,
    private val reach: Float,
    private val phase: Float,
    private val step: Float,
) {
    fun height(x: Float): Float {
        val near = (x - center) / reach
        // It is calm at both ends, where the line stops.
        val shore = (minOf(x - start, end - x) / length).coerceIn(0f, 1f)
        val swell = amplitude * shore * (Look.calm + (1f - Look.calm) * exp(-near * near))
        return middle + swell * sin(2 * PI.toFloat() * ((x - start) / length - phase))
    }

    fun trace(path: Path, from: Float, to: Float) {
        if (to <= from) return
        path.moveTo(from, height(from))
        var x = from
        while (to - x > step) {
            x += step
            path.lineTo(x, height(x))
        }
        path.lineTo(to, height(to))
    }
}

private val Look get() = TurnLook.shared.wave
