package io.github.m4r1vs.heycomputer.ui.overlay

import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.sqrt

/** Pure 2D vector in pixels or dimensionless scale factors. */
data class Vec2(val x: Float = 0f, val y: Float = 0f)

/** Directional lock resolved once pointer travel clears [OrbGestureConfig.touchSlopDp]. */
enum class OrbGestureDirection { UNDECIDED, DOWN, LEFT, RIGHT, OTHER }

/** Active selection while the leftward conversation picker is engaged. */
sealed interface PickerTarget {
    data object None : PickerTarget
    data object SearchConversations : PickerTarget
    data class Item(val index: Int) : PickerTarget
}

/**
 * Spatial (dp) and temporal (ms) thresholds for directional gestures on the right-edge orb.
 *
 * Defaults are tuned around the orb's resting depth (~50dp from the right edge) so pulling
 * downward commits directly 1:1 while pulling leftward blooms the conversation picker with a
 * tight right-bezel cancel zone and steady vertical scrub hysteresis.
 */
data class OrbGestureConfig(
    val touchSlopDp: Float = 14f,
    val directionBias: Float = 0.85f,
    val downCommitDp: Float = 52f,
    val downReleaseHysteresisDp: Float = 40f,
    val downAutoCommitDp: Float = 136f,
    val downFlickMinDp: Float = 20f,
    val downFlickVelocityDpPerSec: Float = 550f,
    val downRubberLimitDp: Float = 148f,
    val leftCommitDp: Float = 40f,
    val leftQuickFlickMinDp: Float = 26f,
    val leftQuickFlickMaxDurationMs: Long = 260L,
    val leftQuickFlickVelocityDpPerSec: Float = 720f,
    val leftQuickFlickMaxVerticalDp: Float = 28f,
    val scrubStepDp: Float = 44f,
    val scrubHysteresisDp: Float = 7f,
    val cancelEdgeZoneDp: Float = 20f,
    val cancelExitHysteresisDp: Float = 12f,
    val cancelRampWidthDp: Float = 26f,
    /** More than for the others: a thumb that swipes down may drift to the right. */
    val rightBias: Float = 1.2f,
    val rightCommitDp: Float = 26f,
    val rightReleaseHysteresisDp: Float = 18f,
    val rightFlickMinDp: Float = 16f,
    val rightFlickVelocityDpPerSec: Float = 500f,
)

data class OrbGestureSnapshot(
    val isTouching: Boolean = false,
    val direction: OrbGestureDirection = OrbGestureDirection.UNDECIDED,
    /** Visual rubber-banded displacement of the orb in pixels. */
    val dragOffset: Vec2 = Vec2(),
    /** Raw displacement from touch-down in pixels. */
    val rawDelta: Vec2 = Vec2(),
    /** 0..1 progress toward swipe-down commit (can exceed 1 slightly on deep pull). */
    val downProgress: Float = 0f,
    val downCommitted: Boolean = false,
    /** 0..1 progress toward leftward picker bloom. */
    val leftProgress: Float = 0f,
    val pickerEngaged: Boolean = false,
    val pickerTarget: PickerTarget = PickerTarget.None,
    val inCancelZone: Boolean = false,
    /** 0..1 smooth visual retraction as thumb slides back toward the right edge. */
    val cancelProgress: Float = 0f,
    /** Vertical finger displacement from where the picker engaged, in pixels. */
    val scrubOffsetY: Float = 0f,
    /** Whether it is far enough into the edge to go back in there when it is let go. */
    val rightCommitted: Boolean = false,
)

sealed interface OrbGestureResult {
    data object None : OrbGestureResult
    data object TapOpenTyping : OrbGestureResult
    data class SwipeDownOpenTyping(
        val visualOffsetY: Float,
        val velocityYPxPerSec: Float,
    ) : OrbGestureResult
    data object QuickFlickOpenConversations : OrbGestureResult
    data class PickerSelectConversation(val index: Int) : OrbGestureResult
    data object PickerSelectSearchConversations : OrbGestureResult
    data object PickerCancelled : OrbGestureResult

    /** Back into the edge it came from. */
    data object PushedBack : OrbGestureResult
}

/**
 * Symmetric, monotonic rubber-band curve bounded by `[-limit, +limit]`.
 *
 * Tracks 1:1 for the first 55% of [limit] so short gesture thresholds feel directly coupled to
 * the thumb, then transitions C1-smoothly onto an asymptotic hyperbola that never exceeds [limit].
 */
fun rubberBand(distance: Float, limit: Float): Float {
    if (!limit.isFinite() || limit <= 0f || distance.isNaN() || distance == 0f) return 0f
    if (distance.isInfinite()) return if (distance > 0f) limit else -limit

    val absDist = abs(distance)
    val knee = limit * RUBBER_LINEAR_RATIO
    val mag = if (absDist <= knee) {
        absDist
    } else {
        val headroom = limit - knee
        val excess = absDist - knee
        (knee + (excess * headroom) / (excess + headroom)).coerceAtMost(limit)
    }
    return if (distance < 0f) -mag else mag
}

/**
 * Organic 3D volume-preserving elongation `(scaleX, scaleY)` for the orb as it stretches downward.
 *
 * Keeping `scaleX * scaleX * scaleY == 1` matches a spherical liquid drop pulling into a teardrop.
 */
fun teardropScale(downProgress: Float): Vec2 {
    val p = if (downProgress.isFinite()) downProgress.coerceIn(0f, MAX_DOWN_PROGRESS) else 0f
    val scaleY = 1f + TEARDROP_ELONGATION * p
    val scaleX = 1f / sqrt(scaleY)
    return Vec2(x = scaleX, y = scaleY)
}

/**
 * Maps vertical picker scrub travel [scrubY] to a [PickerTarget], applying ±[scrubHysteresisPx]
 * deadbands around every slot boundary (`0 until itemCount` for conversations and `itemCount` for
 * the bottom [PickerTarget.SearchConversations] slot) so finger jitter never flickers between
 * adjacent entries.
 */
fun resolvePickerTarget(
    scrubY: Float,
    itemCount: Int,
    inCancelZone: Boolean,
    previousTarget: PickerTarget,
    scrubStepPx: Float,
    scrubHysteresisPx: Float,
): PickerTarget {
    if (inCancelZone || !scrubY.isFinite()) return PickerTarget.None
    if (itemCount <= 0) return PickerTarget.SearchConversations

    val step = scrubStepPx.coerceAtLeast(1f)
    val hyst = scrubHysteresisPx.coerceIn(0f, step * MAX_HYSTERESIS_FRACTION)
    val maxSlot = itemCount

    val prevSlot = when (previousTarget) {
        is PickerTarget.Item -> previousTarget.index.coerceIn(0, itemCount - 1)
        PickerTarget.SearchConversations -> itemCount
        PickerTarget.None -> null
    }

    val slot = if (prevSlot != null) {
        val downCandidate = floor((scrubY - hyst) / step).toInt().coerceIn(0, maxSlot)
        val upCandidate = floor((scrubY + hyst) / step).toInt().coerceIn(0, maxSlot)
        when {
            downCandidate > prevSlot -> downCandidate
            upCandidate < prevSlot -> upCandidate
            else -> prevSlot
        }
    } else {
        floor(scrubY / step).toInt().coerceIn(0, maxSlot)
    }
    return if (slot == itemCount) PickerTarget.SearchConversations else PickerTarget.Item(slot)
}

/**
 * Pure stateful recognizer for a single touch gesture on the floating edge orb.
 *
 * Designed to be reused across consecutive touches: each [onDown] resets internal gesture state
 * and its rolling velocity buffer cleanly.
 */
class OrbGestureTracker(val config: OrbGestureConfig = OrbGestureConfig()) {
    private val velocityBuffer = VelocityRingBuffer()

    private var active: Boolean = false
    private var finished: Boolean = false
    private var downX: Float = 0f
    private var downY: Float = 0f
    private var downTimeMs: Long = 0L
    private var screenWidthPx: Float = 0f
    private var density: Float = 1f

    private var direction: OrbGestureDirection = OrbGestureDirection.UNDECIDED
    private var downCommitted: Boolean = false
    private var rightCommitted: Boolean = false
    private var pickerEngaged: Boolean = false
    private var pickerAnchorY: Float = 0f
    private var maxVerticalTravelPx: Float = 0f
    private var pickerTarget: PickerTarget = PickerTarget.None
    private var inCancelZone: Boolean = false
    private var lastSnapshot: OrbGestureSnapshot = OrbGestureSnapshot()

    fun onDown(
        x: Float,
        y: Float,
        timeMs: Long,
        screenWidthPx: Float,
        density: Float,
    ): OrbGestureSnapshot {
        resetState()
        this.density = density.coerceAtLeast(MIN_DENSITY)
        this.screenWidthPx = screenWidthPx.coerceAtLeast(0f)
        downX = x
        downY = y
        downTimeMs = timeMs
        pickerAnchorY = y
        active = true
        finished = false
        velocityBuffer.add(x, y, timeMs)
        lastSnapshot = OrbGestureSnapshot(isTouching = true)
        return lastSnapshot
    }

    fun onMove(
        x: Float,
        y: Float,
        timeMs: Long,
        itemCount: Int,
    ): Pair<OrbGestureSnapshot, OrbGestureResult> {
        if (!active || finished) return lastSnapshot to OrbGestureResult.None

        velocityBuffer.add(x, y, timeMs)
        val dx = x - downX
        val dy = y - downY

        val touchSlopPx = dpToPx(config.touchSlopDp)
        if (direction == OrbGestureDirection.UNDECIDED && hypot(dx, dy) >= touchSlopPx) {
            direction = when {
                dy > 0f && dy >= abs(dx) * config.directionBias -> OrbGestureDirection.DOWN
                dx < 0f && -dx >= abs(dy) * config.directionBias -> OrbGestureDirection.LEFT
                dx > 0f && dx >= abs(dy) * config.rightBias -> OrbGestureDirection.RIGHT
                else -> OrbGestureDirection.OTHER
            }
        }

        return when (direction) {
            OrbGestureDirection.UNDECIDED -> {
                val snapshot = OrbGestureSnapshot(
                    isTouching = true,
                    direction = OrbGestureDirection.UNDECIDED,
                    rawDelta = Vec2(dx, dy),
                )
                lastSnapshot = snapshot
                snapshot to OrbGestureResult.None
            }

            OrbGestureDirection.DOWN -> handleDownMove(dx, dy)

            OrbGestureDirection.LEFT -> handleLeftMove(x, y, dx, dy, itemCount)

            OrbGestureDirection.RIGHT -> handleRightMove(dx, dy)

            OrbGestureDirection.OTHER -> {
                val otherLimitPx = dpToPx(OTHER_RUBBER_LIMIT_DP)
                val snapshot = OrbGestureSnapshot(
                    isTouching = true,
                    direction = OrbGestureDirection.OTHER,
                    dragOffset = Vec2(
                        x = rubberBand(dx, otherLimitPx) * OTHER_DAMPING_FACTOR,
                        y = rubberBand(dy, otherLimitPx) * OTHER_DAMPING_FACTOR,
                    ),
                    rawDelta = Vec2(dx, dy),
                )
                lastSnapshot = snapshot
                snapshot to OrbGestureResult.None
            }
        }
    }

    fun onUp(x: Float, y: Float, timeMs: Long, itemCount: Int): OrbGestureResult {
        if (!active || finished) return OrbGestureResult.None

        // Fold release coordinates into the tracker so velocity and final thresholds reflect lift-off.
        val (snapshot, moveResult) = onMove(x, y, timeMs, itemCount)
        if (moveResult !is OrbGestureResult.None) {
            lastSnapshot = OrbGestureSnapshot(isTouching = false)
            return moveResult
        }

        val velocity = velocityBuffer.velocityPxPerSec()
        val durationMs = (timeMs - downTimeMs).coerceAtLeast(0L)
        val dx = x - downX
        val dy = y - downY

        val result = when (direction) {
            OrbGestureDirection.UNDECIDED -> OrbGestureResult.TapOpenTyping

            OrbGestureDirection.DOWN -> {
                val downFlickMinPx = dpToPx(config.downFlickMinDp)
                val downFlickVelocityPx = dpToPx(config.downFlickVelocityDpPerSec)
                if (downCommitted || (dy >= downFlickMinPx && velocity.y >= downFlickVelocityPx)) {
                    OrbGestureResult.SwipeDownOpenTyping(
                        visualOffsetY = snapshot.dragOffset.y,
                        velocityYPxPerSec = velocity.y.coerceAtLeast(0f),
                    )
                } else {
                    OrbGestureResult.None
                }
            }

            OrbGestureDirection.LEFT -> resolveLeftRelease(dx, durationMs, velocity.x, itemCount)

            OrbGestureDirection.RIGHT -> {
                val isFlick = dx >= dpToPx(config.rightFlickMinDp) &&
                    velocity.x >= dpToPx(config.rightFlickVelocityDpPerSec)
                if (rightCommitted || isFlick) OrbGestureResult.PushedBack else OrbGestureResult.None
            }

            OrbGestureDirection.OTHER -> OrbGestureResult.None
        }

        active = false
        finished = true
        lastSnapshot = OrbGestureSnapshot(isTouching = false)
        return result
    }

    fun onCancel(): OrbGestureResult {
        val wasPickerEngaged = active && !finished && pickerEngaged
        resetState()
        return if (wasPickerEngaged) {
            OrbGestureResult.PickerCancelled
        } else {
            OrbGestureResult.None
        }
    }

    private fun handleDownMove(dx: Float, dy: Float): Pair<OrbGestureSnapshot, OrbGestureResult> {
        val downCommitPx = dpToPx(config.downCommitDp)
        val downReleaseHysteresisPx = dpToPx(config.downReleaseHysteresisDp)
        val downAutoCommitPx = dpToPx(config.downAutoCommitDp)
        val downRubberLimitPx = dpToPx(config.downRubberLimitDp)

        val offsetY = if (dy >= 0f) {
            rubberBand(dy, downRubberLimitPx)
        } else {
            dy * UPWARD_GIVE_FACTOR
        }
        val offsetX = rubberBand(dx, dpToPx(DOWN_HORIZ_LIMIT_DP)) * DAMPED_AXIS_FACTOR
        val downProgress = if (downCommitPx > 0f) {
            (offsetY / downCommitPx).coerceIn(0f, MAX_DOWN_PROGRESS)
        } else {
            0f
        }

        if (!downCommitted && offsetY >= downCommitPx) {
            downCommitted = true
        } else if (downCommitted && offsetY < downReleaseHysteresisPx) {
            downCommitted = false
        }

        val autoCommit = dy >= downAutoCommitPx
        if (autoCommit) {
            downCommitted = true
        }

        val snapshot = OrbGestureSnapshot(
            isTouching = !autoCommit,
            direction = OrbGestureDirection.DOWN,
            dragOffset = Vec2(x = offsetX, y = offsetY),
            rawDelta = Vec2(x = dx, y = dy),
            downProgress = downProgress,
            downCommitted = downCommitted,
        )
        lastSnapshot = snapshot

        if (autoCommit) {
            active = false
            finished = true
            val velocity = velocityBuffer.velocityPxPerSec()
            return snapshot to OrbGestureResult.SwipeDownOpenTyping(
                visualOffsetY = offsetY,
                velocityYPxPerSec = velocity.y.coerceAtLeast(0f),
            )
        }
        return snapshot to OrbGestureResult.None
    }

    private fun handleRightMove(dx: Float, dy: Float): Pair<OrbGestureSnapshot, OrbGestureResult> {
        rightCommitted = dx >= dpToPx(if (rightCommitted) config.rightReleaseHysteresisDp else config.rightCommitDp)
        val snapshot = OrbGestureSnapshot(
            isTouching = true,
            direction = OrbGestureDirection.RIGHT,
            dragOffset = Vec2(
                x = dx.coerceAtLeast(0f),
                y = rubberBand(dy, dpToPx(LEFT_VERT_LIMIT_DP)) * DAMPED_AXIS_FACTOR,
            ),
            rawDelta = Vec2(dx, dy),
            rightCommitted = rightCommitted,
        )
        lastSnapshot = snapshot
        return snapshot to OrbGestureResult.None
    }

    private fun handleLeftMove(
        x: Float,
        y: Float,
        dx: Float,
        dy: Float,
        itemCount: Int,
    ): Pair<OrbGestureSnapshot, OrbGestureResult> {
        val leftCommitPx = dpToPx(config.leftCommitDp)
        val pullLeft = (-dx).coerceAtLeast(0f)
        val leftProgress = if (leftCommitPx > 0f) {
            (pullLeft / leftCommitPx).coerceIn(0f, 1f)
        } else {
            1f
        }

        val offsetX = if (pullLeft > 0f) {
            -rubberBand(pullLeft, leftCommitPx * LEFT_RUBBER_LIMIT_FACTOR)
        } else {
            0f
        }
        val offsetY = rubberBand(dy, dpToPx(LEFT_VERT_LIMIT_DP)) * DAMPED_AXIS_FACTOR

        if (!pickerEngaged) {
            maxVerticalTravelPx = maxOf(maxVerticalTravelPx, abs(dy))
            if (pullLeft >= leftCommitPx) {
                pickerEngaged = true
                pickerAnchorY = y
                maxVerticalTravelPx = 0f
                pickerTarget = if (itemCount > 0) PickerTarget.Item(0) else PickerTarget.SearchConversations
            }
        }

        var scrubY = 0f
        var cancelProgress = 0f
        if (pickerEngaged) {
            scrubY = y - pickerAnchorY
            maxVerticalTravelPx = maxOf(maxVerticalTravelPx, abs(scrubY))

            val cancelEdgeZonePx = dpToPx(config.cancelEdgeZoneDp)
            val cancelExitHysteresisPx = dpToPx(config.cancelExitHysteresisDp).coerceAtLeast(0f)
            val cancelRampWidthPx = dpToPx(config.cancelRampWidthDp)
            val distFromRightEdge = (screenWidthPx - x).coerceAtLeast(0f)
            // Keep cancel latched across a hysteresis band once entered so thumb tremor near the
            // bezel cannot flicker between cancelling and selecting an item.
            inCancelZone = if (inCancelZone) {
                distFromRightEdge <= cancelEdgeZonePx + cancelExitHysteresisPx
            } else {
                distFromRightEdge <= cancelEdgeZonePx
            }
            cancelProgress = if (inCancelZone) {
                1f
            } else if (cancelRampWidthPx > 0f) {
                (1f - (distFromRightEdge - cancelEdgeZonePx) / cancelRampWidthPx).coerceIn(0f, 1f)
            } else {
                0f
            }

            pickerTarget = resolvePickerTarget(
                scrubY = scrubY,
                itemCount = itemCount,
                inCancelZone = inCancelZone,
                previousTarget = pickerTarget,
                scrubStepPx = dpToPx(config.scrubStepDp),
                scrubHysteresisPx = dpToPx(config.scrubHysteresisDp),
            )
        }

        val snapshot = OrbGestureSnapshot(
            isTouching = true,
            direction = OrbGestureDirection.LEFT,
            dragOffset = Vec2(x = offsetX, y = offsetY),
            rawDelta = Vec2(x = dx, y = dy),
            leftProgress = leftProgress,
            pickerEngaged = pickerEngaged,
            pickerTarget = pickerTarget,
            inCancelZone = inCancelZone,
            cancelProgress = cancelProgress,
            scrubOffsetY = scrubY,
        )
        lastSnapshot = snapshot
        return snapshot to OrbGestureResult.None
    }

    private fun resolveLeftRelease(
        dx: Float,
        durationMs: Long,
        vxPxPerSec: Float,
        itemCount: Int,
    ): OrbGestureResult {
        val pullLeft = (-dx).coerceAtLeast(0f)
        val leftQuickFlickMinPx = dpToPx(config.leftQuickFlickMinDp)
        val leftQuickFlickVelocityPx = dpToPx(config.leftQuickFlickVelocityDpPerSec)
        val leftQuickFlickMaxVerticalPx = dpToPx(config.leftQuickFlickMaxVerticalDp)

        // Check quick flick before picker selection so a fast horizontal flick opens the list
        // immediately, unless the thumb slid into cancel or scrubbed vertically to pick an item.
        val canQuickFlick = !inCancelZone && maxVerticalTravelPx < leftQuickFlickMaxVerticalPx
        val isQuickFlick = canQuickFlick &&
            pullLeft >= leftQuickFlickMinPx &&
            (durationMs <= config.leftQuickFlickMaxDurationMs || -vxPxPerSec >= leftQuickFlickVelocityPx)

        return when {
            isQuickFlick -> OrbGestureResult.QuickFlickOpenConversations
            pickerEngaged -> {
                if (inCancelZone) {
                    OrbGestureResult.PickerCancelled
                } else {
                    when (val target = pickerTarget) {
                        PickerTarget.SearchConversations -> OrbGestureResult.PickerSelectSearchConversations
                        is PickerTarget.Item -> {
                            if (itemCount > 0) {
                                OrbGestureResult.PickerSelectConversation(
                                    target.index.coerceIn(0, itemCount - 1),
                                )
                            } else {
                                OrbGestureResult.PickerCancelled
                            }
                        }
                        PickerTarget.None -> OrbGestureResult.PickerCancelled
                    }
                }
            }
            else -> OrbGestureResult.None
        }
    }

    private fun resetState() {
        rightCommitted = false
        velocityBuffer.clear()
        active = false
        finished = false
        downX = 0f
        downY = 0f
        downTimeMs = 0L
        direction = OrbGestureDirection.UNDECIDED
        downCommitted = false
        pickerEngaged = false
        pickerAnchorY = 0f
        maxVerticalTravelPx = 0f
        pickerTarget = PickerTarget.None
        inCancelZone = false
        lastSnapshot = OrbGestureSnapshot()
    }

    private fun dpToPx(dp: Float): Float = dp * density
}

/**
 * Allocation-free ring buffer estimating recent pointer velocity over the last [VELOCITY_WINDOW_MS].
 *
 * Deduplicates zero-dt timestamps and anchors regression times at the newest sample in `Long`
 * arithmetic so large monotonic clock values never lose float precision.
 */
private class VelocityRingBuffer(private val capacity: Int = VELOCITY_BUFFER_SIZE) {
    private val xs = FloatArray(capacity)
    private val ys = FloatArray(capacity)
    private val times = LongArray(capacity)
    private var head = 0
    private var count = 0

    fun clear() {
        head = 0
        count = 0
    }

    fun add(x: Float, y: Float, timeMs: Long) {
        if (count > 0) {
            val lastIdx = (head - 1 + capacity) % capacity
            val lastTime = times[lastIdx]
            if (timeMs < lastTime) return
            if (timeMs == lastTime) {
                xs[lastIdx] = x
                ys[lastIdx] = y
                return
            }
        }
        xs[head] = x
        ys[head] = y
        times[head] = timeMs
        head = (head + 1) % capacity
        if (count < capacity) count++
    }

    fun velocityPxPerSec(): Vec2 {
        if (count < 2) return Vec2()
        val newestIdx = (head - 1 + capacity) % capacity
        val newestTime = times[newestIdx]
        val windowStart = newestTime - VELOCITY_WINDOW_MS

        var inWindow = 0
        for (k in 0 until count) {
            val idx = (newestIdx - k + capacity) % capacity
            if (times[idx] >= windowStart) {
                inWindow++
            } else {
                break
            }
        }

        if (inWindow < 2) {
            // Sparse event streams may span slightly more than 90ms between consecutive moves;
            // fall back to the immediate predecessor unless the finger has been idle too long.
            val prevIdx = (newestIdx - 1 + capacity) % capacity
            val dtMs = newestTime - times[prevIdx]
            if (dtMs <= 0L || dtMs > VELOCITY_FALLBACK_MAX_DT_MS) return Vec2()
            val dtSec = dtMs / 1000f
            return Vec2(
                x = sanitizeFloat((xs[newestIdx] - xs[prevIdx]) / dtSec),
                y = sanitizeFloat((ys[newestIdx] - ys[prevIdx]) / dtSec),
            )
        }

        var sumT = 0.0
        var sumX = 0.0
        var sumY = 0.0
        for (k in 0 until inWindow) {
            val idx = (newestIdx - k + capacity) % capacity
            sumT += (times[idx] - newestTime).toDouble()
            sumX += xs[idx].toDouble()
            sumY += ys[idx].toDouble()
        }
        val meanT = sumT / inWindow
        val meanX = sumX / inWindow
        val meanY = sumY / inWindow

        var varT = 0.0
        var covTX = 0.0
        var covTY = 0.0
        for (k in 0 until inWindow) {
            val idx = (newestIdx - k + capacity) % capacity
            val dt = (times[idx] - newestTime).toDouble() - meanT
            varT += dt * dt
            covTX += dt * (xs[idx].toDouble() - meanX)
            covTY += dt * (ys[idx].toDouble() - meanY)
        }
        if (varT <= 1e-6) return Vec2()

        val vx = (covTX / varT * 1000.0).toFloat()
        val vy = (covTY / varT * 1000.0).toFloat()
        return Vec2(x = sanitizeFloat(vx), y = sanitizeFloat(vy))
    }

    private fun sanitizeFloat(value: Float): Float =
        if (!value.isFinite() || value == 0f) 0f else value
}

private const val RUBBER_LINEAR_RATIO = 0.55f
private const val UPWARD_GIVE_FACTOR = 0.18f
private const val DOWN_HORIZ_LIMIT_DP = 24f
private const val LEFT_VERT_LIMIT_DP = 18f
private const val DAMPED_AXIS_FACTOR = 0.25f
private const val LEFT_RUBBER_LIMIT_FACTOR = 1.15f
private const val OTHER_RUBBER_LIMIT_DP = 48f
private const val OTHER_DAMPING_FACTOR = 0.18f
private const val MAX_DOWN_PROGRESS = 1.5f
private const val TEARDROP_ELONGATION = 0.22f
private const val MAX_HYSTERESIS_FRACTION = 0.45f
private const val MIN_DENSITY = 0.01f

private const val VELOCITY_BUFFER_SIZE = 16
private const val VELOCITY_WINDOW_MS = 90L
private const val VELOCITY_FALLBACK_MAX_DT_MS = 200L
