package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.util.lerp
import kotlin.math.abs

/**
 * Where the control pill sits on a display that is [width] wide and whose top system bars end at
 * [barsBottom], in pixels. The thread comes directly out of the mascot inside the pill rather than
 * the camera cutout.
 */
data class PillPlace(
    val width: Float,
    val displayHeight: Float,
    val barsBottom: Float,
    /** Of the display. */
    val corner: Float,
    val density: Float,
) {
    private val dp get() = density
    val pillTop get() = barsBottom + 8 * dp
    val pillMiddle get() = pillTop + PILL_HEIGHT * dp / 2f

    /** Whether the centered pill at its resting position would cover what happens at [spot]. */
    fun isUnderPill(spot: Offset) =
        spot.y > pillTop - 28 * dp &&
            spot.y < pillTop + (PILL_HEIGHT + 28) * dp &&
            abs(spot.x - width / 2f) < 150 * dp

    /**
     * Downward offset (in pixels) needed so the pill clears any top-area target cleanly while
     * letting the thread arc upward from the mascot to the target.
     */
    fun asideOffsetFor(spots: List<Offset>): Float {
        val under = spots.filter(::isUnderPill)
        if (under.isEmpty()) return 0f
        val lowestY = under.maxOf { it.y }
        val desiredTop = maxOf(
            pillTop + MIN_ASIDE * dp,
            lowestY + TARGET_CLEARANCE * dp,
        ).coerceAtMost(pillTop + MAX_ASIDE * dp)
        return (desiredTop - pillTop).coerceAtLeast(0f)
    }

    /** Of the overlay window, with room for dynamic downward dodge, shadow, and springs. */
    val height get() = pillTop + (PILL_HEIGHT + MAX_ASIDE + 32) * dp

    companion object {
        const val PILL_HEIGHT = 68f

        /** Minimum downward dodge when an action targets the area under the pill, in dp. */
        const val MIN_ASIDE = 96f

        /** Maximum downward dodge so the pill stays near the top bar, in dp. */
        const val MAX_ASIDE = 148f

        /** Minimum vertical gap between the target center and the dodged pill's top edge, in dp. */
        const val TARGET_CLEARANCE = 52f
    }
}

/**
 * Drives the full control pill's presence, dynamic downward dodge, stop-drop farewell, and
 * completion release ripple centered on the mascot.
 */
internal class PillMotion {
    val presence = Animatable(0f)

    /** Downward pixel offset when dodging an action near the top of the screen. */
    val aside = Animatable(0f)

    /** The pill tilts and drops when the owner taps Stop. */
    val drop = Animatable(0f)

    /** Concentric handback ring that expands around the mascot when control ends. */
    val release = Animatable(0f)

    /** Measured width of the pill in pixels. */
    var pillWidth by mutableIntStateOf(0)

    /** Live screen-space center of the [ComputerEyes] mascot inside the pill. */
    fun mascotCenter(place: PillPlace): Offset {
        val dp = place.density
        val halfPillH = PillPlace.PILL_HEIGHT * dp / 2f
        val x = if (pillWidth > 0) (place.width - pillWidth) / 2f + halfPillH else place.width / 2f
        val enterOffset = (1f - presence.value.coerceIn(0f, 1f)) * ENTER_OFFSET_DP * dp
        val y = place.pillMiddle + aside.value + drop.value * DROP_OFFSET_DP * dp - enterOffset
        return Offset(x, y)
    }

    fun DrawScope.drawRelease(place: PillPlace, color: Color, rim: Color) {
        val gone = release.value
        if (gone <= 0f || gone >= 1f) return
        val dp = place.density
        val spread = 1f - (1f - gone) * (1f - gone)
        val center = Offset(
            x = if (pillWidth > 0) {
                (place.width - pillWidth) / 2f + PillPlace.PILL_HEIGHT * dp / 2f
            } else {
                place.width / 2f
            },
            y = place.pillMiddle + aside.value,
        )
        val radius = lerp(EYES / 2f, EYES / 2f + 22f, spread) * dp
        val alpha = 1f - gone * gone
        for ((tone, width) in listOf(rim to THREAD + 2 * RIM, color to THREAD)) {
            drawCircle(tone, radius, center, alpha, Stroke(width * dp))
        }
    }

    companion object {
        /** The width of the mascot shape inside the pill, in dp. */
        const val EYES = 58f
        const val ENTER_OFFSET_DP = 18f
        const val DROP_OFFSET_DP = 40f
        private const val THREAD = 2.5f
        const val RIM = 1.25f

        const val LEAVE_MS = 240
        const val DROP_MS = 380
        const val RELEASE_MS = 380
    }
}
