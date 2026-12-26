package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MotionScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** A value that starts and stops with a spring, and can be sent elsewhere on its way without a jolt. */
private typealias Sprung = Animatable<Float, AnimationVector1D>

/** What is in the card for one [question], so that a next one starts afresh even when it cuts in. */
internal class QuestionCard(val question: LabQuestion) {
    val headline = Arrival()
    val actions = Arrival()

    /** How far the chosen button took the whole width. */
    val take: Sprung = Animatable(0f)
    val check: Sprung = Animatable(0f)
    var answer by mutableStateOf<String?>(null)

    /** Not before it can be read, so that a tap meant for what was there before is no answer. */
    val takesAnswer by derivedStateOf { answer == null && actions.alpha.value > 0.5f }

    class Arrival {
        val alpha: Sprung = Animatable(0f)
        val rise: Sprung = Animatable(0f)
    }
}

/**
 * One body that is either the shape on the wave or the card. The springs only ever get new targets and
 * are never cancelled, so each step can cut into the one before and takes over its speed.
 */
internal class QuestionStageState(
    private val scope: CoroutineScope,
    private val motion: MotionScheme,
    private val haptics: HapticsPlayer,
) {
    /** 1 while the wave runs, 0 while it rests: how fast it goes and how high it is. */
    val pace: Sprung = Animatable(1f)
    val swell: Sprung = Animatable(1f)

    /** 0 for the shape, 1 for the card. */
    val width: Sprung = Animatable(0f)
    val height: Sprung = Animatable(0f)
    val tint: Sprung = Animatable(0f)
    val hop: Sprung = Animatable(0f)

    var card by mutableStateOf<QuestionCard?>(null)
        private set
    var onAnswer: (LabQuestion) -> Unit = {}
    var onSettled: (LabQuestion, String) -> Unit = { _, _ -> }

    private var isConfirming = false
    private var next: LabQuestion? = null
    private var order: Job? = null

    fun ask(question: LabQuestion) {
        // The answer before is always confirmed first.
        if (isConfirming) next = question else enter(question)
    }

    private fun enter(question: LabQuestion) = inOrder {
        pace.to(0f, motion.defaultEffectsSpec())
        swell.to(0f, motion.defaultSpatialSpec())
        val new = QuestionCard(question)
        val old = card
        if (old == null) {
            // It is there from the start, so that to lay out its text does not cost a frame of the move.
            card = new
            delay(REST_MS)
        } else {
            // The one before is gone by the time the card is on its way back.
            snapshotFlow { old.headline.alpha.value + old.actions.alpha.value }.first { it < 0.05f }
            card = new
        }
        tint.to(1f, motion.defaultEffectsSpec())
        // The one large move of a turn: at the default speed it is over before the eye has followed it.
        width.to(1f, motion.slowSpatialSpec())
        height.to(1f, motion.slowSpatialSpec())
        // Its edge is then past the first letter.
        snapshotFlow { minOf(width.value, height.value) }.first { it > 0.84f }
        new.headline.arrive()
        delay(STAGGER_MS)
        new.actions.arrive()
        snapshotFlow { height.value }.first { it > 0.95f }
        haptics.play(HapticCue.QUESTION_ASKED)
    }

    fun answer(text: String) {
        val card = card?.takeIf { it.takesAnswer } ?: return
        card.answer = text
        isConfirming = true
        onAnswer(card.question)
        inOrder {
            // It may have been answered before all of it was there.
            card.headline.arrive()
            card.actions.arrive()
            width.to(1f, motion.defaultSpatialSpec())
            height.to(1f, motion.defaultSpatialSpec())
            card.take.to(1f, motion.defaultSpatialSpec())
            delay(CHECK_MS)
            card.check.to(1f, motion.slowSpatialSpec())
            haptics.play(HapticCue.LOCAL_ACTION_DONE)
            delay(CONFIRM_MS)
            isConfirming = false
            val following = next
            next = null
            card.headline.alpha.to(0f, motion.fastEffectsSpec())
            card.actions.alpha.to(0f, motion.fastEffectsSpec())
            if (following == null) leave()
            onSettled(card.question, text)
            if (following != null) enter(following)
        }
    }

    private fun leave() = inOrder {
        // The edge of the card would else cut through text that can still be read.
        delay(FADE_MS)
        width.to(0f, motion.defaultSpatialSpec())
        height.to(0f, motion.defaultSpatialSpec())
        snapshotFlow { height.value }.first { it < 0.5f }
        tint.to(0f, motion.slowEffectsSpec())
        snapshotFlow { height.value }.first { it < 0.08f }
        pace.to(1f, motion.slowSpatialSpec())
        swell.to(1f, motion.slowSpatialSpec())
        // As at each new step of the turn.
        scope.launch { hop.animateTo(0f, spring(Look.jump.damping, Look.jump.stiffness), Look.jump.velocity) }
        card = null
    }

    private suspend fun QuestionCard.Arrival.arrive() {
        alpha.to(1f, motion.slowEffectsSpec())
        rise.to(1f, motion.defaultSpatialSpec())
    }

    /** Only the waiting between the steps is cancelled by the next order. */
    private fun inOrder(steps: suspend CoroutineScope.() -> Unit) {
        order?.cancel()
        order = scope.launch(block = steps)
    }

    /** Runs on its own: cancelled together with an order, it would lose its speed. */
    private fun Sprung.to(target: Float, spec: FiniteAnimationSpec<Float>) {
        scope.launch { animateTo(target, spec) }
    }

    private companion object {
        /** Until the water is nearly flat. */
        const val REST_MS = 150L
        const val STAGGER_MS = 50L
        const val FADE_MS = 50L
        const val CHECK_MS = 90L
        const val CONFIRM_MS = 480L
    }
}

/** The thinking wave, whose shape is also the card of the question in [state]. */
@Composable
internal fun QuestionStage(state: QuestionStageState, onTyping: (Boolean) -> Unit, modifier: Modifier = Modifier) {
    val clock = remember { WaveClock() }
    LaunchedEffect(state) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        // No frames while there is only a question to read.
        snapshotFlow { state.pace.value != 0f || state.swell.value != 0f }.collectLatest { isAwake ->
            if (!isAwake) return@collectLatest
            var last = withInfiniteAnimationFrameMillis { it }
            while (true) {
                withInfiniteAnimationFrameMillis {
                    clock.advance((it - last).toFloat(), state.pace.value.coerceAtLeast(0f))
                    last = it
                }
            }
        }
    }

    val colors = MaterialTheme.colorScheme
    val outline = remember { Path() }
    val wave = remember { Path() }
    var cardHeight by remember { mutableIntStateOf(0) }

    Box(
        modifier
            .fillMaxWidth()
            .drawWithContent {
                val tint = state.tint.value.coerceIn(0f, 1f)
                val radius = Look.radius.dp.toPx()
                val x = radius + (size.width - 2 * radius) * clock.place
                val water = Water(
                    width = size.width,
                    middle = Look.height.dp.toPx() * Look.middle,
                    center = x,
                    amplitude = Look.amplitude.dp.toPx() * state.swell.value.coerceAtLeast(0f),
                    length = Look.length.dp.toPx(),
                    reach = Look.reach.dp.toPx(),
                    phase = clock.phase,
                )

                val wide = state.width.value
                val tall = state.height.value
                // On its way back the spring goes a little beyond the shape: it is squeezed and comes back.
                val body = radius * (1f + 4f * minOf(wide, tall, 0f))
                val y = water.height(x) - state.hop.value * Look.jump.height.dp.toPx()
                val full = Rect(0f, 0f, size.width, cardHeight.toFloat())
                val bounds = Rect(
                    left = lerp(x - body, full.left, wide.coerceAtLeast(0f)),
                    right = lerp(x + body, full.right, wide.coerceAtLeast(0f)),
                    top = lerp(y - body, full.top, tall.coerceAtLeast(0f)),
                    bottom = lerp(y + body, full.bottom, tall.coerceAtLeast(0f)),
                )

                // The card pushes the line aside: there is no moment at which it has to be hidden.
                val gap = Look.gap.dp.toPx()
                val line = Look.line.dp.toPx()
                val calm = colors.secondaryContainer
                val crest = lerp(colors.primary, calm, 1f - state.swell.value.coerceIn(0f, 1f))
                wave.rewind()
                water.trace(wave, line / 2, bounds.left - gap)
                water.trace(wave, bounds.right + gap, size.width - line / 2)
                drawPath(
                    path = wave,
                    brush = Brush.horizontalGradient(
                        listOf(calm, crest, calm),
                        startX = x - size.width * Look.fade,
                        endX = x + size.width * Look.fade,
                    ),
                    style = Stroke(line, cap = StrokeCap.Round, join = StrokeJoin.Round),
                )

                val grown = minOf(wide, tall).coerceIn(0f, 1f)
                bounds.traceBody(
                    path = outline,
                    corner = CARD_CORNER.toPx(),
                    grown = grown,
                    lobes = clock.lobes,
                    // As far as a wheel turns on that way.
                    turn = x / radius,
                )
                drawPath(outline, lerp(colors.primary, colors.tertiaryContainer, tint))
                if (state.card != null) clipPath(outline) { this@drawWithContent.drawContent() }
            }
            .layout { measurable, constraints ->
                // The content is where it will be from the first frame on, so it can also be hit there.
                val content = measurable.measure(constraints)
                if (state.card != null) cardHeight = content.height
                val flat = Look.height.dp.roundToPx()
                val height = lerp(flat.toFloat(), cardHeight.toFloat(), state.height.value).toInt()
                layout(content.width, height.coerceAtLeast(flat)) { content.place(0, 0) }
            },
    ) {
        val card = state.card
        if (card != null) {
            Box(Modifier.animateContentSize(MaterialTheme.motionScheme.defaultSpatialSpec())) {
                QuestionContent(card, onAnswer = state::answer, onTyping = onTyping)
            }
        }
    }
}

/** Where the wave and its shape are. It can slow down and speed up without a jump, unlike a function of the time. */
private class WaveClock {
    private val lobe = Lobes()
    private var crossing by mutableFloatStateOf(Look.startMs / Look.crossingMs)
    private var beat by mutableFloatStateOf(Look.startMs.toFloat() / Look.shapeMs)
    var phase by mutableFloatStateOf(Look.startMs / Look.waveMs)
        private set

    /** From one end to the other, slower at the ends, where it turns around. */
    val place: Float get() = (1f - cos(PI.toFloat() * crossing)) / 2f

    val lobes: (turn: Float) -> Float
        get() {
            val change = (beat % 1f * Look.shapeMs / Look.changeMs).coerceAtMost(1f)
            return lobe.at(beat.toInt(), FastOutSlowInEasing.transform(change))
        }

    fun advance(millis: Float, pace: Float) {
        crossing += millis * pace / Look.crossingMs
        beat += millis * pace / Look.shapeMs
        // The water goes on while it calms down.
        phase += millis / Look.waveMs
    }
}

/** The water at one moment: its height at each place, highest around [center]. */
private class Water(
    private val width: Float,
    private val middle: Float,
    private val center: Float,
    private val amplitude: Float,
    private val length: Float,
    private val reach: Float,
    private val phase: Float,
) {
    fun height(x: Float): Float {
        val near = (x - center) / reach
        // It is calm at both ends, where the line stops.
        val shore = (minOf(x, width - x) / length).coerceIn(0f, 1f)
        val swell = amplitude * shore * (Look.calm + (1f - Look.calm) * exp(-near * near))
        return middle + swell * sin(2 * PI.toFloat() * (x / length - phase))
    }

    fun trace(path: Path, from: Float, to: Float) {
        if (to <= from) return
        path.moveTo(from, height(from))
        var x = from
        while (to - x > STEP_PX) {
            x += STEP_PX
            path.lineTo(x, height(x))
        }
        path.lineTo(to, height(to))
    }

    private companion object {
        const val STEP_PX = 8f
    }
}

private val Look get() = TurnLook.shared.wave
