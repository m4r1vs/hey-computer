package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.toRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlinx.coroutines.currentCoroutineContext

/**
 * The bar while it listens. The color of the microphone runs out of the button until it fills the bar,
 * and each sound then runs from the button around the edge: its height at a place is how loud it was
 * when it left the button. Silence is a thin line.
 */
@Stable
internal class VoiceEdge {
    val flood = Animatable(0f)
    private val trail = VoiceTrail()
    private var now by mutableLongStateOf(0L)
    private val outline = Path().apply { fillType = PathFillType.EvenOdd }

    /** How loud it is, from 0 to 1, without the steps in which the recognizer reports it. */
    var loudness by mutableFloatStateOf(0f)

    val isSounding: Boolean get() = trail.isSounding

    fun hear(level: Float, atMs: Long) {
        trail.hear(level, atMs)
        loudness = trail.loudness
        now = atMs
    }

    /** Fills the bar, with its edge and [corner] as they are now. [button] is where its middle is. */
    fun DrawScope.drawBar(corner: Float, button: Offset, resting: Color, listening: Color, edge: Color) {
        val flooded = flood.value.coerceIn(0f, 1f)
        if (flooded == 0f) {
            drawRoundRect(resting, cornerRadius = CornerRadius(corner))
            return
        }
        val time = now
        val way = BarOutline(size.width, size.height, corner)
        val steps = (way.length / STEP.toPx()).roundToInt()
        val speed = SPEED.toPx() / 1_000f
        val wavelength = RIPPLE.toPx()
        // The line comes out of the button, and goes back into it, at the front of the color.
        val front = way.length / 2 * flooded
        val soft = FRONT.toPx()
        val half = way.length / 2

        val outer = CornerRadius(corner)
        outline.rewind()
        outline.addRoundRect(RoundRect(size.toRect(), outer))
        if (flooded == 1f) {
            drawPath(outline, listening)
        } else {
            drawPath(outline, resting)
            clipPath(outline) {
                drawCircle(listening, hypot(button.x, maxOf(button.y, size.height - button.y)) * flooded, button)
            }
        }

        // What is between the outline and the sound along it.
        for (step in 0..steps) {
            val s = way.length * step / steps
            val far = way.fromButton(s)
            val reached = if (flooded == 1f) 1f else ((front - far) / soft).coerceIn(0f, 1f)
            val phase = far / wavelength - time % RIPPLE_MS / RIPPLE_MS.toFloat()
            val ripple = 0.6f + 0.4f * sin(2 * PI.toFloat() * phase)
            val high = reached * (CALM.toPx() + LOUD.toPx() * trail.at(far / speed) * ripple * room(far, half))
            way.at(s, -high) { x, y -> if (step == 0) outline.moveTo(x, y) else outline.lineTo(x, y) }
        }
        outline.close()
        drawPath(outline, edge)
    }

    /**
     * It is calm around the button, whose points are to be seen, and at the other end, where the sounds
     * from both sides meet.
     */
    private fun DrawScope.room(far: Float, half: Float): Float {
        val leaves = smooth((far - 36.dp.toPx()) / 64.dp.toPx())
        val meets = smooth((half - far) / 72.dp.toPx())
        return leaves * (0.2f + 0.8f * meets) * (1f - 0.35f * far / half)
    }

    private fun smooth(part: Float): Float = part.coerceIn(0f, 1f).let { it * it * (3 - 2 * it) }

    private companion object {
        val STEP = 4.dp

        /** How far a sound gets in a second: it is all around the bar when the next word comes. */
        val SPEED = 520.dp
        val FRONT = 56.dp

        /** From the edge inwards, where the text leaves room for it. What sits on the bar is not lifted. */
        val CALM = 1.5.dp
        val LOUD = 11.dp
        val RIPPLE = 52.dp
        const val RIPPLE_MS = 560L
    }
}

/** How loud it was during the last moments. */
internal class VoiceTrail {
    private val samples = FloatArray(SIZE)
    private var last = -1L
    private var lastMs = 0L
    var loudness = 0f
        private set

    val isSounding: Boolean get() = samples.any { it > SILENCE }

    /** To be called for each frame. It is quick to rise and slow to fall, as a voice is to the ear. */
    fun hear(level: Float, atMs: Long) {
        val now = atMs / STEP_MS
        if (last < 0 || now - last > SIZE) {
            samples.fill(0f)
            last = now - 1
            lastMs = atMs - STEP_MS
        }
        val before = loudness
        val time = (atMs - lastMs).coerceAtLeast(0L)
        val toward = level.coerceIn(0f, 1f)
        loudness += (toward - loudness) * (1f - exp(-time / if (toward > loudness) RISE_MS else FALL_MS))
        val passed = (now - last).toInt()
        for (i in 1..passed) samples[index(last + i)] = before + (loudness - before) * i / passed
        last = now
        lastMs = atMs
    }

    /** How loud it was [ageMs] ago. */
    fun at(ageMs: Float): Float {
        if (last < 0) return 0f
        val steps = (ageMs / STEP_MS).coerceIn(0f, SIZE - 2f)
        val whole = steps.toInt()
        val newer = samples[index(last - whole)]
        return newer + (samples[index(last - whole - 1)] - newer) * (steps - whole)
    }

    private fun index(step: Long) = step.mod(SIZE)

    private companion object {
        const val STEP_MS = 8L

        /** A little more than a second. */
        const val SIZE = 160
        const val RISE_MS = 35f
        const val FALL_MS = 130f
        const val SILENCE = 0.02f
    }
}

/** [level] is null while it does not listen. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun rememberVoiceEdge(level: (() -> Float)?): VoiceEdge {
    val edge = remember { VoiceEdge() }
    val motion = MaterialTheme.motionScheme
    val current by rememberUpdatedState(level)
    val isListening = level != null
    LaunchedEffect(isListening) {
        edge.flood.animateTo(if (isListening) 1f else 0f, motion.slowEffectsSpec())
    }
    LaunchedEffect(isListening) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) {
            // The edge stays a line then, and only the button is as large as it is loud.
            snapshotFlow { current?.invoke() ?: 0f }.collect { edge.loudness = it }
        }
        while (isListening || edge.flood.value > 0f || edge.isSounding) {
            withInfiniteAnimationFrameMillis { edge.hear(current?.invoke() ?: 0f, it) }
        }
    }
    return edge
}
