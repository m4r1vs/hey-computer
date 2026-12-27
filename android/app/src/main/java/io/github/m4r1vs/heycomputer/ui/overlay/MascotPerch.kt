package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.animate
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.util.lerp
import kotlin.math.sqrt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * The upper edge that the mascot looks over: of the input bar, or of the card above it. It sticks to that edge
 * while the keyboard or a growing answer moves it, and springs over to the next one.
 */
@Stable
internal class MascotPerch(private val scope: CoroutineScope, private val spec: FiniteAnimationSpec<Float>) {
    private val tops = HashMap<Any, Float>()
    private var wanted: Any? = null
    private var support: Any? = null

    /** Where that edge is, in the root. */
    var edge by mutableStateOf<Float?>(null)
        private set

    /** How far the mascot still is from it. */
    private var gap by mutableFloatStateOf(0f)
    private var velocity = 0f
    private var closing: Job? = null

    /** The edge as the mascot sees it on its way there. */
    val top: Float? get() = edge?.plus(gap)

    /** [support] may have no place yet, then it stays where it is until there is one. */
    fun standOn(support: Any) {
        wanted = support
        settle()
    }

    fun place(support: Any, top: Float) {
        tops[support] = top
        settle()
    }

    fun forget(support: Any) {
        tops.remove(support)
    }

    private fun settle() {
        val next = tops[wanted] ?: return
        val last = top
        if (support != wanted && last != null && last != next) {
            gap = last - next
            closing?.cancel()
            closing = scope.launch {
                animate(gap, 0f, velocity, spec) { value, speed ->
                    gap = value
                    velocity = speed
                }
            }
        }
        support = wanted
        edge = next
    }
}

/** Parts of the mascot's size. */
internal object MascotFit {
    /** From its middle down to the edge, when the whole face is above it. */
    const val UP = 0.27f

    /** How wide its body is, whatever its shape. */
    const val BODY = 0.92f

    /** From its middle up to the edge, when nothing of it is left above. */
    const val AWAY = 0.62f

    /** Its height above the edge. */
    const val ABOVE = UP + 0.5f
}

/** Where its middle is: [rise] goes from 0, behind the edge, to 1. */
internal fun mascotMiddle(edge: Float, size: Float, rise: Float): Float =
    edge - size * lerp(-MascotFit.AWAY, MascotFit.UP, rise)

/**
 * Where its middle is on the way: in the middle of the [drop] at first, then up to its edge and over to the side it
 * will be [to], as far as the drop already reaches. So it is carried, and never falls out.
 */
internal fun inTheDrop(drop: Rect, to: Offset, size: Float, isMirrored: Boolean, flown: Float): Offset {
    val inset = minOf(size, drop.width / 2)
    val climb = smoothStep(flown.within(0.35f, 0.9f))
    val carried = Offset(
        x = if (isMirrored) drop.right - inset else drop.left + inset,
        y = lerp(drop.top + minOf(size, drop.height) / 2, drop.top - size * MascotFit.UP, climb),
    )
    return lerp(carried, to, smoothStep(flown.within(0.6f, 1f)))
}

/** Whether it is not in the way of the status bar, which a card as high as the screen gets close to. */
internal fun hasRoomAbove(edge: Float, statusBar: Float, size: Float): Boolean =
    edge - statusBar >= size * MascotFit.ABOVE

/**
 * A leap between two places, along the way that something thrown takes. It gets [clear] above the higher one, and
 * both can move meanwhile.
 */
internal class Leap(private val from: Offset, private val to: Offset, clear: Float) {
    private val top = minOf(from.y, to.y) - clear
    private val up = sqrt(from.y - top)
    private val down = sqrt(to.y - top)

    /** When it is at its highest, from 0 to 1. */
    val turnsAt = up / (up + down)

    fun at(part: Float): Offset {
        val fall = (part - turnsAt) * (up + down)
        return Offset(lerp(from.x, to.x, part), top + fall * fall)
    }
}
