package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.spring
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.util.lerp
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.collectLatest

/**
 * Where the pill is on a display that is [width] wide and whose bars at the top end at [barsBottom], in
 * pixels. The thread comes out of the camera's [hole], or from behind the upper edge if there is none.
 */
data class PillPlace(
    val width: Float,
    val displayHeight: Float,
    val barsBottom: Float,
    val hole: Rect?,
    /** Of the display. */
    val corner: Float,
    val density: Float,
) {
    private val dp get() = density
    val pillTop get() = barsBottom + 8 * dp
    val pillMiddle get() = pillTop + PILL_HEIGHT * dp / 2

    /** Whether the pill would cover what happens at [spot]. */
    fun isUnderPill(spot: Offset) = spot.y > pillTop - 24 * dp && spot.y < pillTop + (PILL_HEIGHT + 24) * dp &&
        abs(spot.x - width / 2) < 130 * dp

    val anchor get() = hole?.center ?: Offset(width / 2, -8 * dp)
    val holeRadius get() = hole?.let { it.minDimension / 2 } ?: 0f

    /** Where the weight hangs. */
    val home get() = Offset(anchor.x, maxOf(anchor.y + holeRadius, 28 * dp) + 30 * dp)

    /** Large enough for a finger, wherever the weight swings. */
    val homeTouch
        get() = Rect(home.x - 28 * dp, home.y - 24 * dp, home.x + 28 * dp, home.y + (24 + LET_OUT) * dp)

    /** Of the window, with room for the shadow and for the springs. */
    val height get() = maxOf(pillTop + (PILL_HEIGHT + ASIDE + 24) * dp, homeTouch.bottom + 8 * dp)

    companion object {
        const val PILL_HEIGHT = 68f

        /** How far down the pill goes to make room. */
        const val ASIDE = 92f

        /** How far the weight sinks while it thinks for long. */
        const val LET_OUT = 26f
    }
}

/**
 * Between the pill and the weight on its thread there is one number, [open], so that a new action can turn
 * the movement around at any moment. The shape behind the eyes is the weight: all else goes and comes
 * around it.
 */
internal class PillMotion {
    val open = Animatable(1f)
    val presence = Animatable(0f)

    /** The ring that goes out from the hole when the phone is given back. */
    val release = Animatable(0f)

    /** At 1 it is below what it would cover. */
    val aside = Animatable(0f)

    /** The pill falls when its thread is cut. */
    val drop = Animatable(0f)

    /** Hops when it waits for its owner. */
    val hop = Animatable(0f)

    /** Of the pill without what moves it. */
    var pillWidth by mutableIntStateOf(0)
    private var sway by mutableStateOf(Offset.Zero)
    private var slack by mutableStateOf(Offset.Zero)

    /** 1 is as large as in the pill, 0 as small as on the thread. */
    val grown: Float
        get() {
            val part = (open.value / 0.6f).coerceAtMost(1f)
            // Slower towards the end, where the pill begins to unroll.
            return part * (2 - part)
        }

    /** How much of the pill beside the eyes is there. */
    val unrolled get() = ((open.value - 0.4f) / 0.6f).coerceAtLeast(0f)
    val awake get() = ((grown - 0.3f) / 0.5f).coerceIn(0f, 1f)
    val hanging get() = (1f - grown).coerceIn(0f, 1f)

    /** How far the thread has come from the hole to the weight. */
    private val caught get() = ((0.75f - grown) / 0.5f).coerceIn(0f, 1f)

    val scale: Float
        get() {
            val size = lerp(WEIGHT / EYES, 1f, grown)
            val here = presence.value.coerceAtLeast(0f)
            return size * lerp(here.coerceAtMost(1f), here, 1f - hanging)
        }

    /** The middle of the shape. [restX] is where it is in the pill. */
    fun middle(place: PillPlace, restX: Float): Offset {
        val dp = place.density
        val away = 1f - presence.value
        // Out of the hole, and into it again.
        val inPill = lerp(Offset(restX, place.pillMiddle + (aside.value * PillPlace.ASIDE - hop.value * 9) * dp), Offset(place.anchor.x, place.anchor.y), away)
        val onThread = lerp(place.home + sway * dp, place.anchor, away)
        return lerp(onThread, inPill, grown)
    }

    /** The pill is in the middle, with the shape at its left end. */
    fun restX(place: PillPlace) = (place.width - pillWidth + place.density * PillPlace.PILL_HEIGHT) / 2

    /** Lets the weight swing as long as it hangs. */
    suspend fun swing(place: PillPlace, restX: () -> Float) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return
        snapshotFlow { open.value < 0.98f }.collectLatest { isHanging ->
            sway = Offset.Zero
            slack = Offset.Zero
            if (!isHanging) return@collectLatest
            var speed = Offset.Zero
            var age = 0f
            var last = withFrameNanos { it }
            var belly = (place.anchor + middle(place, restX())) / 2f
            while (true) {
                withFrameNanos { now ->
                    val seconds = ((now - last) / 1e9f).coerceAtMost(0.05f)
                    last = now
                    age += seconds
                    sway = Offset(9 * sin(age * TURN / 2.6f), PillPlace.LET_OUT * (1 - exp(-age / 20)))
                    // The middle of the thread comes after the weight, which bends the thread.
                    val straight = (place.anchor + middle(place, restX())) / 2f
                    val steps = (seconds / 0.004f).toInt() + 1
                    repeat(steps) {
                        val pull = (straight - belly) * STIFFNESS - speed * (2 * 0.45f * sqrt(STIFFNESS))
                        speed += pull * (seconds / steps)
                        belly += speed * (seconds / steps)
                    }
                    slack = belly - straight
                }
            }
        }
    }

    fun DrawScope.drawThread(place: PillPlace, restX: Float, color: Color, rim: Color) {
        val dp = place.density
        val from = place.anchor
        val far = caught
        if (far > 0f && release.value == 0f) {
            val to = middle(place, restX)
            // The curve goes through the belly halfway. Only the part up to `far` of it is there.
            val control = (from + to) / 2f + slack * 2f
            val turn = lerp(from, control, far)
            val end = lerp(turn, lerp(control, to, far), far)
            val thread = Path().apply {
                moveTo(from.x, from.y)
                quadraticTo(turn.x, turn.y, end.x, end.y)
            }
            val hole = Path().apply { place.hole?.let { addOval(Rect(from, place.holeRadius)) } }
            // Nothing can be seen in the hole, so pictures of the display do not show it either.
            clipPath(hole, ClipOp.Difference) {
                for ((tone, width) in listOf(rim to THREAD + 2 * RIM, color to THREAD)) {
                    drawPath(thread, tone, style = Stroke(width * dp, cap = StrokeCap.Round))
                    if (place.hole != null) {
                        drawCircle(tone, place.holeRadius + THREAD / 2 * dp, from, far, Stroke(width * dp))
                    }
                }
            }
        }
        val gone = release.value
        if (gone > 0f && gone < 1f) {
            val spread = 1 - (1 - gone) * (1 - gone)
            for ((tone, width) in listOf(rim to THREAD + 2 * RIM, color to THREAD)) {
                drawCircle(tone, place.holeRadius + lerp(THREAD / 2, 22f, spread) * dp, from, 1 - gone * gone, Stroke(width * dp))
            }
        }
    }

    companion object {
        /** The width of the shape in the pill and on the thread, in dp. */
        const val EYES = 58f
        const val WEIGHT = 32f
        private const val THREAD = 2.5f
        const val RIM = 1.25f
        private const val STIFFNESS = 170f
        private const val TURN = 2 * PI.toFloat()

        /** Softer than the way back, which has to keep up with an action. */
        val DrawTogether = spring<Float>(dampingRatio = 0.85f, stiffness = 80f)

        /** Gives in once before it is reeled in, as one draws at a thread to bring it back. */
        val ReelIn = CubicBezierEasing(0.5f, -0.5f, 0.75f, 0.6f)
        const val REEL_IN_MS = 460
        const val DROP_MS = 380
        const val RELEASE_MS = 520
    }
}
