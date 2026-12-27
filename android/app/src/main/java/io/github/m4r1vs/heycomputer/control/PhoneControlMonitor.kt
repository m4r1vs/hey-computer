package io.github.m4r1vs.heycomputer.control

import io.github.m4r1vs.heycomputer.accessibility.GesturePathMath
import io.github.m4r1vs.heycomputer.accessibility.PathPt
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.GestureStroke
import io.github.m4r1vs.heycomputer.wire.NodeExecAuth
import io.github.m4r1vs.heycomputer.wire.PhoneClockAction
import io.github.m4r1vs.heycomputer.wire.PhoneDeviceAction
import io.github.m4r1vs.heycomputer.wire.PhoneGlobalAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiStep
import io.github.m4r1vs.heycomputer.wire.Reply
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlin.math.abs
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.transformWhile
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** What the assistant does with the phone, in the one word that is shown. It never tells of any content. */
enum class PhoneDeed(val word: String) {
    LOOKING("Looking"),
    SCROLLING("Scrolling"),
    DRAGGING("Dragging"),
    ZOOMING("Zooming"),
    TAPPING("Tapping"),
    TYPING("Typing"),
    OPENING("Opening"),
    NAVIGATING("Navigating"),
    THINKING("Thinking"),
    STOPPED("Stopped"),
}

/** A place on the display, in pixels. */
data class ScreenPoint(val x: Float, val y: Float)

data class FinishedTurnSummary(
    val turnId: Long,
    val conversationId: Long,
    val promptText: String,
    val answerMarkdown: String,
    val statusNotes: List<StatusNote> = emptyList(),
    val widgets: List<WidgetSpec> = emptyList(),
    val errorMessage: String? = null,
)

data class PhoneControl(
    val turnId: Long,
    val conversationId: Long,
    val deed: PhoneDeed,
    val target: ScreenPoint? = null,
    val direction: ScrollDirection? = null,
    /** Where the finger goes to from [target]. */
    val end: ScreenPoint? = null,
    /** Sampled primary finger trajectory for multi-point / curved paths and pinch. */
    val path: List<ScreenPoint>? = null,
    /** Synchronized second finger trajectory for two-finger pinch/simultaneous gestures. */
    val secondaryPath: List<ScreenPoint>? = null,
    /** Stationary hold before movement starts (e.g. drag-and-drop pickup), in ms. */
    val holdStartMs: Int? = null,
    /** Stationary dwell at the path end before lifting, in ms. */
    val holdEndMs: Int? = null,
    /** How long the finger moves (or stays down on a tap), if the action says it. */
    val fingerMs: Int? = null,
    /** Number of rapid taps (`1..=3`) for multi-tap ripples. */
    val tapCount: Int? = null,
    val global: PhoneGlobalAction? = null,
    /** Delay in ms before the gesture begins (used to synchronize [ThreadTool]). */
    val lookAheadMs: Int = PhoneControlMonitor.LOOK_AHEAD_MS.toInt(),
    /** True while the underlying action is still actively executing (not in afterglow). */
    val isExecuting: Boolean = false,
    /** Another one for each action, also for two that are alike. */
    val step: Int = 0,
)

/**
 * Knows whether the assistant controls the phone: from the first action of a turn that can be seen on the
 * display until the turn ends, also while it thinks in between. The turn may have been started on another
 * device, so its end comes from the conversation, which [follow] attaches to.
 *
 * A turn that was stopped here stays stopped, whether or not the server hears of it. Must be called on
 * [scope]'s one thread.
 */
class PhoneControlMonitor(
    private val scope: CoroutineScope,
    private val follow: (conversationId: Long) -> Flow<Reply>,
    private val cancelTurn: suspend (turnId: Long) -> Result<Unit>,
    private val centerOfNode: (index: Int) -> ScreenPoint? = { null },
    private val onQuestionAsked: (conversationId: Long, turnId: Long) -> Unit = { _, _ -> },
    private val onControlFinished: (FinishedTurnSummary) -> Unit = {},
) {
    private val _control = MutableStateFlow<PhoneControl?>(null)
    val control: StateFlow<PhoneControl?> = _control.asStateFlow()

    private val stoppedTurns = ArrayDeque<Long>()
    private var steps = 0
    private var following: Job? = null
    private var leaving: Job? = null

    fun isStopped(turnId: Long): Boolean = turnId in stoppedTurns

    suspend fun <T> during(auth: NodeExecAuth, action: PhoneUiAction, block: suspend () -> T): T =
        during(auth, action.deed()?.let { auth.does(it).with(action) }, LOOK_AHEAD_MS, block)

    suspend fun <T> duringBatchStep(auth: NodeExecAuth, step: PhoneUiStep, block: suspend () -> T): T =
        during(auth, step.deed()?.let { auth.does(it).with(step) }, BATCH_LOOK_AHEAD_MS, block)

    suspend fun <T> during(auth: NodeExecAuth, action: PhoneDeviceAction, block: suspend () -> T): T =
        during(auth, action.deed()?.let { auth.does(it) }, LOOK_AHEAD_MS, block)

    suspend fun <T> during(auth: NodeExecAuth, action: PhoneClockAction, block: suspend () -> T): T =
        during(auth, action.deed()?.let { auth.does(it) }, LOOK_AHEAD_MS, block)

    /**
     * Updates the active [PhoneDeed.SCROLLING] overlay with the exact coordinates
     * and duration of each individual swipe inside a multi-swipe action (such as
     * `scroll_collect`) so the tool animation repeats in 1:1 lockstep with the screen.
     */
    fun pulseSwipe(auth: NodeExecAuth, start: ScreenPoint, end: ScreenPoint, durationMs: Int) {
        if (isStopped(auth.turnId)) return
        val step = ++steps
        _control.value = PhoneControl(
            turnId = auth.turnId,
            conversationId = auth.conversationId,
            deed = PhoneDeed.SCROLLING,
            target = start,
            end = end,
            direction = swipeDirection(
                start.x.toInt(),
                start.y.toInt(),
                end.x.toInt(),
                end.y.toInt(),
            ),
            fingerMs = durationMs,
            lookAheadMs = 0,
            isExecuting = true,
            step = step,
        )
        leaveWhenIdle(auth.turnId)
    }

    /**
     * Updates the active [PhoneDeed.DRAGGING] overlay with the sampled trajectory and timings of
     * each subsequent stroke inside a multi-stroke `gesture_path` call so [ThreadTool] tracks
     * every stroke in 1:1 lockstep.
     */
    fun pulseGestureStroke(
        auth: NodeExecAuth,
        path: List<ScreenPoint>,
        secondaryPath: List<ScreenPoint>? = null,
        holdStartMs: Int = 0,
        durationMs: Int = 300,
        holdEndMs: Int = 0,
    ) {
        if (isStopped(auth.turnId) || path.isEmpty()) return
        val step = ++steps
        _control.value = PhoneControl(
            turnId = auth.turnId,
            conversationId = auth.conversationId,
            deed = PhoneDeed.DRAGGING,
            target = path.first(),
            end = path.last(),
            path = path,
            secondaryPath = secondaryPath,
            holdStartMs = holdStartMs.takeIf { it > 0 },
            holdEndMs = holdEndMs.takeIf { it > 0 },
            fingerMs = durationMs,
            lookAheadMs = 0,
            isExecuting = true,
            step = step,
        )
        leaveWhenIdle(auth.turnId)
    }

    private fun NodeExecAuth.does(deed: PhoneDeed) = PhoneControl(turnId, conversationId, deed)

    private suspend fun <T> during(
        auth: NodeExecAuth,
        control: PhoneControl?,
        lookAheadMs: Long,
        block: suspend () -> T,
    ): T {
        if (control == null) return block()
        val deed = control.deed
        val effectiveLookAhead =
            if (lookAheadMs > 0L && deed != PhoneDeed.LOOKING && deed != PhoneDeed.OPENING) lookAheadMs else 0L
        val step = ++steps
        _control.value = control.copy(
            lookAheadMs = effectiveLookAhead.toInt(),
            isExecuting = true,
            step = step,
        )
        leaveWhenIdle(auth.turnId)
        followTurn(auth)
        // The eyes and the tool are there before the finger is.
        if (effectiveLookAhead > 0L) delay(effectiveLookAhead)
        try {
            return block()
        } finally {
            val endStep = _control.value?.step ?: step
            _control.update { now ->
                if (now != null && now.turnId == auth.turnId && now.deed == deed && now.isExecuting) {
                    now.copy(isExecuting = false)
                } else {
                    now
                }
            }
            scope.launch {
                delay(afterglowOf(deed))
                _control.update { now ->
                    if (now?.step == endStep && now.deed == deed && !now.isExecuting) {
                        now.copy(
                            deed = PhoneDeed.THINKING,
                            target = null,
                            end = null,
                            path = null,
                            secondaryPath = null,
                            holdStartMs = null,
                            holdEndMs = null,
                            fingerMs = null,
                            tapCount = null,
                        )
                    } else {
                        now
                    }
                }
            }
        }
    }

    /** The owner takes the phone back: nothing more of this turn happens here, and the server cancels it. */
    fun stop() {
        val turnId = _control.value?.turnId ?: return
        if (isStopped(turnId)) return
        stoppedTurns.addLast(turnId)
        if (stoppedTurns.size > STOPPED_TURNS) stoppedTurns.removeFirst()
        following?.cancel()
        leaving?.cancel()
        _control.update { it?.copy(deed = PhoneDeed.STOPPED, target = null, step = ++steps) }
        scope.launch { cancelTurn(turnId) }
        scope.launch {
            delay(FAREWELL_MS)
            end(turnId)
        }
    }

    private fun followTurn(auth: NodeExecAuth) {
        val isFollowed = following?.isActive == true && followedTurn == auth.turnId
        if (isFollowed) return
        following?.cancel()
        followedTurn = auth.turnId
        following = scope.launch {
            while (true) {
                if (readTurn(auth)) {
                    end(auth.turnId)
                    return@launch
                }
                delay(RETRY_MS)
            }
        }
    }

    private var followedTurn = 0L

    /** Returns whether the turn is over. If it is not, the connection was lost. */
    private suspend fun readTurn(auth: NodeExecAuth): Boolean {
        var isOver = false
        var promptText = ""
        val statusNotes = mutableListOf<StatusNote>()
        val widgets = mutableListOf<WidgetSpec>()
        var finishedSummary: FinishedTurnSummary? = null
        try {
            follow(auth.conversationId).transformWhile { reply ->
                isOver = when (reply) {
                    is Reply.ThreadSnapshot -> reply.turnId != auth.turnId
                    is Reply.Answer, is Reply.Failed, is Reply.Cancelled -> true
                    // The conversation has no turn that runs: it ended before this could attach.
                    is Reply.Error -> true
                    else -> false
                }
                emit(reply)
                !isOver
            }.collect { reply ->
                when (reply) {
                    is Reply.ThreadSnapshot -> {
                        if (reply.turnId == auth.turnId) {
                            promptText = reply.request
                            statusNotes.clear()
                            statusNotes.addAll(reply.statusNotes)
                            widgets.clear()
                            widgets.addAll(reply.widgets)
                            if (reply.pendingQuestion != null && !isStopped(auth.turnId)) {
                                end(auth.turnId)
                                onQuestionAsked(auth.conversationId, auth.turnId)
                            }
                        }
                    }

                    is Reply.StatusNoteReply -> statusNotes += reply.note

                    is Reply.Widget -> widgets += reply.widget

                    is Reply.Reset -> widgets.clear()

                    is Reply.Question -> {
                        if (!isStopped(auth.turnId)) {
                            // Hide the control pill and open the assistant overlay card so the
                            // owner can answer immediately.
                            end(auth.turnId)
                            onQuestionAsked(auth.conversationId, auth.turnId)
                        }
                    }

                    is Reply.Answer -> {
                        finishedSummary = FinishedTurnSummary(
                            turnId = auth.turnId,
                            conversationId = auth.conversationId,
                            promptText = promptText,
                            answerMarkdown = reply.text,
                            statusNotes = statusNotes.toList(),
                            widgets = reply.widgets.ifEmpty { widgets.toList() },
                        )
                    }

                    // Whoever cancelled it knows, and a nudge goes on in a turn of its own.
                    is Reply.Failed -> if (reply.reason != FailReason.CANCELLED) {
                        finishedSummary = FinishedTurnSummary(
                            turnId = auth.turnId,
                            conversationId = auth.conversationId,
                            promptText = promptText,
                            answerMarkdown = "",
                            statusNotes = statusNotes.toList(),
                            widgets = widgets.toList(),
                            errorMessage = reply.message,
                        )
                    }

                    else -> Unit
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            return false
        }
        val summary = finishedSummary
        if (summary != null && !isStopped(auth.turnId)) {
            end(auth.turnId)
            onControlFinished(summary)
        }
        return isOver
    }

    /** For a turn whose end never comes, or that waits for something else for long. */
    private fun leaveWhenIdle(turnId: Long) {
        leaving?.cancel()
        leaving = scope.launch {
            delay(IDLE_MS)
            following?.cancel()
            end(turnId)
        }
    }

    private fun end(turnId: Long) = _control.update { if (it?.turnId == turnId) null else it }

    private fun PhoneUiAction.deed(): PhoneDeed? = when (this) {
        is PhoneUiAction.CaptureTree, is PhoneUiAction.Screenshot, is PhoneUiAction.WaitForUi -> PhoneDeed.LOOKING
        is PhoneUiAction.ClickNode, is PhoneUiAction.TapNode, is PhoneUiAction.Tap -> PhoneDeed.TAPPING
        is PhoneUiAction.SetText -> PhoneDeed.TYPING
        is PhoneUiAction.ScrollNode, is PhoneUiAction.Swipe, is PhoneUiAction.ScrollCollect -> PhoneDeed.SCROLLING
        is PhoneUiAction.GesturePath -> PhoneDeed.DRAGGING
        is PhoneUiAction.Pinch -> PhoneDeed.ZOOMING
        is PhoneUiAction.HideKeyboard -> PhoneDeed.NAVIGATING
        is PhoneUiAction.WaitMs -> null
        is PhoneUiAction.Batch -> steps.firstNotNullOfOrNull { it.deed() }
        is PhoneUiAction.GlobalAction ->
            if (action == PhoneGlobalAction.MEDIA_PLAY_PAUSE) null else PhoneDeed.NAVIGATING
    }

    private fun PhoneUiStep.deed(): PhoneDeed? = when (this) {
        is PhoneUiStep.CaptureTree, is PhoneUiStep.WaitForUi -> PhoneDeed.LOOKING
        is PhoneUiStep.ClickNode, is PhoneUiStep.TapNode, is PhoneUiStep.Tap -> PhoneDeed.TAPPING
        is PhoneUiStep.SetText -> PhoneDeed.TYPING
        is PhoneUiStep.ScrollNode, is PhoneUiStep.Swipe -> PhoneDeed.SCROLLING
        is PhoneUiStep.GesturePath -> PhoneDeed.DRAGGING
        is PhoneUiStep.Pinch -> PhoneDeed.ZOOMING
        PhoneUiStep.HideKeyboard -> PhoneDeed.NAVIGATING
        is PhoneUiStep.WaitMs -> null
        is PhoneUiStep.GlobalAction ->
            if (action == PhoneGlobalAction.MEDIA_PLAY_PAUSE) null else PhoneDeed.NAVIGATING
    }

    private fun PhoneControl.with(action: PhoneUiAction): PhoneControl = when (action) {
        is PhoneUiAction.ClickNode ->
            copy(target = centerOfNode(action.index), fingerMs = if (action.longClick == true) LONG_CLICK_MS else null)

        is PhoneUiAction.TapNode ->
            copy(
                target = centerOfNode(action.index),
                fingerMs = if (action.longClick == true) LONG_CLICK_MS else null,
                tapCount = action.count,
            )

        is PhoneUiAction.SetText -> copy(target = centerOfNode(action.index))
        is PhoneUiAction.Tap ->
            copy(
                target = ScreenPoint(action.x.toFloat(), action.y.toFloat()),
                fingerMs = action.durationMs,
                tapCount = action.count,
            )

        is PhoneUiAction.ScrollNode ->
            copy(target = action.index?.let(centerOfNode), direction = action.direction)

        is PhoneUiAction.ScrollCollect ->
            copy(
                target = action.index?.let(centerOfNode),
                direction = action.direction ?: ScrollDirection.DOWN,
            )

        is PhoneUiAction.Swipe -> copy(
            target = ScreenPoint(action.startX.toFloat(), action.startY.toFloat()),
            end = ScreenPoint(action.endX.toFloat(), action.endY.toFloat()),
            direction = swipeDirection(action.startX, action.startY, action.endX, action.endY),
            fingerMs = action.durationMs,
        )

        is PhoneUiAction.GesturePath -> withGesturePath(action.strokes, action.simultaneous == true)

        is PhoneUiAction.Pinch -> withPinch(
            cx = action.x.toFloat(),
            cy = action.y.toFloat(),
            startDistance = action.startDistance.toFloat(),
            endDistance = action.endDistance.toFloat(),
            angleDeg = action.angleDeg?.toFloat() ?: 45f,
            rotationDeg = action.rotationDeg?.toFloat() ?: 0f,
            durationMs = action.durationMs ?: 350,
        )

        is PhoneUiAction.GlobalAction -> copy(global = action.action)
        is PhoneUiAction.HideKeyboard -> copy(global = PhoneGlobalAction.BACK)
        is PhoneUiAction.WaitMs,
        is PhoneUiAction.Batch,
        is PhoneUiAction.CaptureTree,
        is PhoneUiAction.Screenshot,
        is PhoneUiAction.WaitForUi,
        -> this
    }

    private fun PhoneControl.with(step: PhoneUiStep): PhoneControl = when (step) {
        is PhoneUiStep.ClickNode ->
            copy(target = centerOfNode(step.index), fingerMs = if (step.longClick == true) LONG_CLICK_MS else null)

        is PhoneUiStep.TapNode ->
            copy(
                target = centerOfNode(step.index),
                fingerMs = if (step.longClick == true) LONG_CLICK_MS else null,
                tapCount = step.count,
            )

        is PhoneUiStep.SetText -> copy(target = centerOfNode(step.index))
        is PhoneUiStep.Tap ->
            copy(
                target = ScreenPoint(step.x.toFloat(), step.y.toFloat()),
                fingerMs = step.durationMs,
                tapCount = step.count,
            )

        is PhoneUiStep.ScrollNode ->
            copy(target = step.index?.let(centerOfNode), direction = step.direction)

        is PhoneUiStep.Swipe -> copy(
            target = ScreenPoint(step.startX.toFloat(), step.startY.toFloat()),
            end = ScreenPoint(step.endX.toFloat(), step.endY.toFloat()),
            direction = swipeDirection(step.startX, step.startY, step.endX, step.endY),
            fingerMs = step.durationMs,
        )

        is PhoneUiStep.GesturePath -> withGesturePath(step.strokes, step.simultaneous == true)

        is PhoneUiStep.Pinch -> withPinch(
            cx = step.x.toFloat(),
            cy = step.y.toFloat(),
            startDistance = step.startDistance.toFloat(),
            endDistance = step.endDistance.toFloat(),
            angleDeg = step.angleDeg?.toFloat() ?: 45f,
            rotationDeg = step.rotationDeg?.toFloat() ?: 0f,
            durationMs = step.durationMs ?: 350,
        )

        is PhoneUiStep.GlobalAction -> copy(global = step.action)
        PhoneUiStep.HideKeyboard -> copy(global = PhoneGlobalAction.BACK)
        is PhoneUiStep.WaitMs,
        is PhoneUiStep.CaptureTree,
        is PhoneUiStep.WaitForUi,
        -> this
    }

    private fun PhoneControl.withGesturePath(strokes: List<GestureStroke>, simultaneous: Boolean): PhoneControl {
        val first = strokes.firstOrNull() ?: return this
        val primaryPts = GesturePathMath.sampleStrokePolyline(
            first.points.map { PathPt(it.x.toFloat(), it.y.toFloat()) },
            smooth = first.smooth == true,
        ).map { ScreenPoint(it.x, it.y) }
        if (primaryPts.isEmpty()) return this
        val secondaryPts = if (simultaneous && strokes.size >= 2) {
            val second = strokes[1]
            GesturePathMath.sampleStrokePolyline(
                second.points.map { PathPt(it.x.toFloat(), it.y.toFloat()) },
                smooth = second.smooth == true,
            ).map { ScreenPoint(it.x, it.y) }.takeIf { it.isNotEmpty() }
        } else {
            null
        }
        val duration = if (simultaneous) {
            strokes.maxOf { it.durationMs ?: 300 }
        } else {
            first.durationMs ?: 300
        }
        return copy(
            target = primaryPts.first(),
            end = primaryPts.last(),
            path = primaryPts,
            secondaryPath = secondaryPts,
            holdStartMs = first.holdStartMs?.takeIf { it > 0 && !simultaneous },
            holdEndMs = first.holdEndMs?.takeIf { it > 0 && !simultaneous },
            fingerMs = duration,
        )
    }

    private fun PhoneControl.withPinch(
        cx: Float,
        cy: Float,
        startDistance: Float,
        endDistance: Float,
        angleDeg: Float,
        rotationDeg: Float,
        durationMs: Int,
    ): PhoneControl {
        val (fingerA, fingerB) = GesturePathMath.pinchPaths(
            cx = cx,
            cy = cy,
            startDistance = startDistance,
            endDistance = endDistance,
            angleDeg = angleDeg,
            rotationDeg = rotationDeg,
        )
        val pathA = fingerA.map { ScreenPoint(it.x, it.y) }
        val pathB = fingerB.map { ScreenPoint(it.x, it.y) }
        return copy(
            target = ScreenPoint(cx, cy),
            end = pathA.lastOrNull(),
            path = pathA,
            secondaryPath = pathB,
            fingerMs = durationMs,
        )
    }

    /** Where the content goes on: a finger that moves up scrolls down. */
    private fun swipeDirection(startX: Int, startY: Int, endX: Int, endY: Int): ScrollDirection {
        val right = startX - endX
        val down = startY - endY
        return when {
            abs(right) > abs(down) -> if (right > 0) ScrollDirection.RIGHT else ScrollDirection.LEFT
            else -> if (down >= 0) ScrollDirection.DOWN else ScrollDirection.UP
        }
    }

    /** Settings that change without anything opening on the display need no eyes. */
    private fun PhoneDeviceAction.deed(): PhoneDeed? = when (this) {
        is PhoneDeviceAction.LaunchApp, is PhoneDeviceAction.OpenIntent -> PhoneDeed.OPENING
        else -> null
    }

    private fun PhoneClockAction.deed(): PhoneDeed? = when (this) {
        PhoneClockAction.ShowAlarms, PhoneClockAction.ShowTimers -> PhoneDeed.OPENING
        else -> null
    }

    companion object {
        const val LOOK_AHEAD_MS = 380L
        /** Faster look-ahead inside multi-step batches so rapid sequences do not stall timers. */
        const val BATCH_LOOK_AHEAD_MS = 100L

        /** How long the word of an action stays when the action is over already. */
        const val AFTERGLOW_MS = 700L

        /** Until the lens has been over the whole display. A look itself is over at once. */
        const val LOOK_AFTERGLOW_MS = 1_200L
        const val LONG_CLICK_MS = 600

        private fun afterglowOf(deed: PhoneDeed) = when (deed) {
            PhoneDeed.LOOKING -> LOOK_AFTERGLOW_MS
            PhoneDeed.TYPING, PhoneDeed.OPENING -> 1_000L
            PhoneDeed.SCROLLING, PhoneDeed.DRAGGING, PhoneDeed.ZOOMING, PhoneDeed.TAPPING,
            PhoneDeed.NAVIGATING, PhoneDeed.THINKING, PhoneDeed.STOPPED,
            -> AFTERGLOW_MS
        }
        const val FAREWELL_MS = 1_100L
        const val RETRY_MS = 3_000L
        const val IDLE_MS = 90_000L
        private const val STOPPED_TURNS = 32
    }
}
