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
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch

/** How high the bar gets and where its text begins, in pixels. */
internal data class BarGoal(val height: Int, val textTop: Int, val isWrapped: Boolean)

/**
 * Text that [isWrapped] is [inset] below the top and has the [row] with the button below itself; else it
 * is in the middle of that row.
 */
internal fun barGoal(row: Int, text: Int, inset: Int, isWrapped: Boolean): BarGoal {
    if (isWrapped) return BarGoal(inset + text + row, inset, true)
    val height = maxOf(row, text)
    return BarGoal(height, (height - text) / 2, false)
}

/**
 * How much higher the bar is for the row of the [chip] at its top and the [lines] below it. The text below keeps the
 * room that it has above itself without them, of which [shared] is enough for both.
 */
internal fun changesHeight(chip: Int, lines: Int, shared: Int): Int = (chip + lines - shared).coerceAtLeast(0)

internal enum class ChipPlace { ABOVE, BESIDE, NONE }

/** What fits into the bar: how high the text can get before it scrolls, and whether it still [isWrapped]. */
internal data class BarRoom(val text: Int, val isWrapped: Boolean, val chip: ChipPlace)

/**
 * On a small screen with a keyboard, the text shows fewer lines so that the [chip] can stay: else changes would go
 * along unseen. With room for less than two lines above the [row] with the button, the text is beside the button after
 * all, where it leaves [shared] above itself. If not even that fits below the chip, the chip gets into the row as well,
 * as long as it [fitsBeside] the text.
 */
internal fun Constraints.barRoom(
    row: Int,
    inset: Int,
    line: Float,
    chip: Int,
    isChipShown: Boolean,
    fitsBeside: Boolean,
    shared: Int,
    isWrapped: Boolean,
): BarRoom {
    val place = when {
        roomAbove(maxOf(row, ceil(line).toInt())) >= chip -> ChipPlace.ABOVE
        fitsBeside -> ChipPlace.BESIDE
        else -> ChipPlace.NONE
    }
    // What is one line in the whole row can be more beside the chip.
    val isNarrow = isChipShown && place == ChipPlace.BESIDE
    if (!hasBoundedHeight || !isWrapped && !isNarrow) return BarRoom(Constraints.Infinity, isWrapped, place)
    val taken = if (isChipShown && place == ChipPlace.ABOVE) chip else 0
    val above = if (isNarrow) 0 else (roomAbove(inset + row + taken) / line).toInt()
    if (above >= MAX_LINES) return BarRoom(Constraints.Infinity, true, place)
    // What is rounded to pixels must not cost a line.
    val lines = if (above >= 2) above else ((row - 2 * shared) / line + 0.1f).toInt().coerceAtLeast(1)
    return BarRoom(ceil(lines * line).toInt(), isWrapped = above >= 2, place)
}

/** What is left for something above a bar of [height]. On a small screen with a keyboard, that is not much. */
internal fun Constraints.roomAbove(height: Int): Int =
    if (hasBoundedHeight) (maxHeight - height).coerceAtLeast(0) else Constraints.Infinity

/** For the list above a bar of [height]. Less than two times a [line] shows nothing that can be read. */
internal fun Constraints.listRoom(height: Int, line: Float): Int =
    roomAbove(height).let { if (it < 2 * line) 0 else it }

/** What moves the bar as a whole. All of it only shows what has happened already. */
@Stable
internal class ComposerMotion {
    /** Set while it is measured. */
    var goal by mutableStateOf<BarGoal?>(null)
    private val height = Animatable(0f)
    private val textTop = Animatable(0f)

    /** What [changesHeight] is to be. Apart from the rest, as what is behind the bar does not move for it. */
    var changesGoal by mutableIntStateOf(0)
    private val changes = Animatable(0f)

    /** Springs go beyond their end. */
    val changesHeight: Int get() = changes.value.roundToInt().coerceAtLeast(0)

    /** What of it there is room for, and where the text is. Set while it is measured. */
    var changesSeen by mutableIntStateOf(0)
    var textLeft = 0
    var textHeight = 0

    suspend fun followChanges(spec: AnimationSpec<Float>) =
        snapshotFlow { changesGoal }.collectLatest { changes.animateTo(it.toFloat(), spec) }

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
    private var sentLeft = 0
    private var sentHeight = 0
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
        sentLeft = textLeft
        sentHeight = textHeight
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

    fun DrawScope.drawDeparture() {
        val text = sent
        val gone = departure
        if (text == null || gone == 1f) return
        clipRect {
            val top = changesSeen + sentTop - LEAVES_BY.toPx() * gone
            clipRect(top = top, bottom = top + sentHeight) {
                val alpha = (1f - gone / MAKES_ROOM).coerceAtLeast(0f)
                drawText(text, topLeft = Offset(sentLeft.toFloat(), top - sentScrolled), alpha = alpha)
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
