package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.spring
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.drawText
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch

/** How high the bar gets and where its text begins, in pixels. */
internal data class BarGoal(val height: Int, val textTop: Int, val isWrapped: Boolean)

/**
 * The first line begins where the only one was, so that the bar just grows when the text wraps. Its
 * [row] with the button stays below. A [notice], if it is higher than 0, is in that row then, and else
 * right below the text, which makes room for it.
 */
internal fun barGoal(row: Int, line: Int, text: Int, notice: Int, gap: Int, isWrapped: Boolean): BarGoal {
    val top = ((row - line) / 2).coerceAtLeast(0)
    return when {
        isWrapped -> BarGoal(top + text + maxOf(row, notice + 2 * gap), top, true)
        notice > 0 -> {
            val height = maxOf(row, text + notice + 6 * gap)
            BarGoal(height, (height - text - notice) / 2, false)
        }
        else -> BarGoal(maxOf(row, text + 2 * gap), top, false)
    }
}

/** What moves the bar as a whole. All of it only shows what has happened already. */
@Stable
internal class ComposerMotion {
    /** Set while it is measured. */
    var goal by mutableStateOf<BarGoal?>(null)
    private val height = Animatable(0f)
    private val textTop = Animatable(0f)

    /** The drop of the assistant flows into the bar where it is at first, so it does not grow into it. */
    private var isPlaced by mutableStateOf(false)

    /** In dp: down and back up after something was sent, and to both sides when something went wrong. */
    val recoil = Animatable(0f)
    val shake = Animatable(0f)

    fun height(goal: BarGoal): Float = if (isPlaced) height.value else goal.height.toFloat()

    fun textTop(goal: BarGoal): Float = if (isPlaced) textTop.value else goal.textTop.toFloat()

    suspend fun followGoal(spec: AnimationSpec<Float>) = snapshotFlow { goal }.filterNotNull().collectLatest {
        if (isPlaced) {
            coroutineScope {
                launch { height.animateTo(it.height.toFloat(), spec) }
                launch { textTop.animateTo(it.textTop.toFloat(), spec) }
            }
        } else {
            height.snapTo(it.height.toFloat())
            textTop.snapTo(it.textTop.toFloat())
            isPlaced = true
        }
    }

    // ---- The text that was sent ----

    /** Whether a turn ran when the bar was composed last. */
    var wasRunning = false
    private var sent: TextLayoutResult? = null
    private var sentScrolled = 0
    private var sentTop = 0f
    private var isLeaving = false
    private var departures by mutableIntStateOf(0)

    /** Until the first frame of its way, the text that was sent is seen where it was. */
    var isWaiting by mutableStateOf(false)
        private set
    private val departed = Animatable(1f)

    private val departure: Float get() = if (isWaiting) 0f else departed.value.coerceIn(0f, 1f)

    /** How much of the placeholder can be seen: it comes as soon as the text that was sent has left. */
    val placeholderAlpha: Float get() = ((departure - MAKES_ROOM) / (1f - MAKES_ROOM)).coerceIn(0f, 1f)

    /** To be called while the text is still there. */
    fun holdText(written: WrittenText) {
        val goal = goal ?: return
        sent = written.layout()
        sentScrolled = written.scrolled()
        sentTop = textTop(goal)
        isLeaving = false
    }

    /** It was not sent after all. */
    fun forgetText() {
        if (!isLeaving) sent = null
    }

    fun departText() {
        if (sent == null || isLeaving) return
        isLeaving = true
        isWaiting = true
        departures++
    }

    suspend fun followDepartures(leave: AnimationSpec<Float>, settle: AnimationSpec<Float>) =
        snapshotFlow { departures }.drop(1).collectLatest {
            coroutineScope {
                launch {
                    departed.snapTo(0f)
                    isWaiting = false
                    departed.animateTo(1f, leave)
                    sent = null
                    isLeaving = false
                }
                launch { recoil.animateTo(0f, settle, initialVelocity = RECOIL) }
            }
        }

    fun DrawScope.drawDeparture(left: Float, maxHeight: Float) {
        val text = sent
        val gone = departure
        if (text == null || gone == 1f) return
        clipRect {
            val rise = -LEAVES_BY.toPx() * gone
            clipRect(top = sentTop + rise, bottom = sentTop + rise + maxHeight) {
                drawText(text, topLeft = Offset(left, sentTop + rise - sentScrolled), alpha = (1f - gone / MAKES_ROOM).coerceAtLeast(0f))
            }
        }
    }

    suspend fun shakeHead() {
        // A spring of the theme is at rest before it gets to the other side.
        shake.animateTo(0f, spring(dampingRatio = 0.3f, stiffness = 900f, visibilityThreshold = 0.1f), SHAKE)
    }

    private companion object {
        val LEAVES_BY = 40.dp
        const val MAKES_ROOM = 0.6f

        /** In dp per second. */
        const val RECOIL = 260f
        const val SHAKE = 330f
    }
}
