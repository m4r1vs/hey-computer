package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.control.PhoneControl
import io.github.m4r1vs.heycomputer.control.PhoneControlMonitor
import io.github.m4r1vs.heycomputer.control.PhoneDeed
import io.github.m4r1vs.heycomputer.wire.PhoneGlobalAction
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.min
import kotlin.math.sign
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.coroutines.currentCoroutineContext

/**
 * What the assistant works with: let out on a thread directly from the [ComputerEyes] mascot inside
 * [ControlPill] to the place where it acts, in the shape of the action's tool, and reeled back
 * into the mascot afterward. [PhoneDeed.LOOKING] uses only the mascot's eyes and shows no thread or
 * tool.
 */
@Composable
internal fun ThreadTool(
    control: PhoneControl?,
    place: PillPlace,
    tool: ToolMotion,
    mascotAt: () -> Offset,
    onTouch: () -> Unit,
) {
    val touch by rememberUpdatedState(onTouch)
    var frame by remember { mutableLongStateOf(0L) }
    LaunchedEffect(tool, control, place) {
        tool.isCalm = currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f
        tool.begin(control, place, mascotAt)
        var last = withFrameNanos { it }
        do {
            withFrameNanos { now ->
                if (tool.advance(((now - last) / 1e9f).coerceAtMost(0.05f))) touch()
                last = now
                frame = now
            }
        } while (tool.isMoving)
    }
    val color = MaterialTheme.colorScheme.primary
    // The theme follows the system and not the app beneath, so every shape carries a contrasting rim.
    val rim = MaterialTheme.colorScheme.surface
    Canvas(Modifier.fillMaxSize()) {
        // The tool is not snapshot state: reading frame triggers redraws while moving.
        frame
        with(tool) { draw(color, rim) }
    }
}

private class Bounce(val damping: Float, val stiffness: Float)

/** A number on a spring. It can get a new [goal] at any time and keeps its speed. */
private class Sprung(var value: Float = 0f) {
    var goal = value
    var speed = 0f

    fun advance(seconds: Float, bounce: Bounce) {
        val force = bounce.stiffness * (goal - value) - 2 * bounce.damping * sqrt(bounce.stiffness) * speed
        speed += force * seconds
        value += speed * seconds
    }

    fun jump(to: Float = goal) {
        goal = to
        value = to
        speed = 0f
    }

    fun isResting(tolerance: Float) = abs(goal - value) < tolerance && abs(speed) < 20 * tolerance
}

/** A continuous touch path (straight or sampled curve), optionally with start/end holds. */
private class PathWay(
    val points: List<Offset>,
    val seconds: Float,
    val isReal: Boolean,
    val holdStartSeconds: Float = 0f,
    val holdEndSeconds: Float = 0f,
) {
    val from: Offset get() = points.first()
    val to: Offset get() = points.last()
    val totalSeconds: Float get() = holdStartSeconds + seconds + holdEndSeconds
    val isUpright: Boolean get() = abs(to.y - from.y) >= abs(to.x - from.x)
    val isMultiSegment: Boolean get() = points.size > 2

    private val cumLen: FloatArray = FloatArray(points.size).also { arr ->
        var acc = 0f
        for (i in 1 until points.size) {
            acc += (points[i] - points[i - 1]).getDistance()
            arr[i] = acc
        }
    }
    private val totalLen: Float get() = cumLen.lastOrNull() ?: 0f

    fun at(elapsed: Float): Offset {
        if (points.size <= 1 || totalLen < 0.5f) return from
        val moveElapsed = elapsed - holdStartSeconds
        if (moveElapsed <= 0f) return from
        val rawPart = (moveElapsed / seconds).coerceIn(0f, 1f)
        val part = if (isReal) rawPart else FastOutSlowInEasing.transform(rawPart)
        return pointAtDistance(part * totalLen)
    }

    fun traceTraveled(out: Path, elapsed: Float): Boolean {
        val moveElapsed = elapsed - holdStartSeconds
        if (points.size <= 1 || moveElapsed <= 0f || totalLen < 0.5f) return false
        val rawPart = (moveElapsed / seconds).coerceIn(0f, 1f)
        val part = if (isReal) rawPart else FastOutSlowInEasing.transform(rawPart)
        val targetDist = part * totalLen
        if (targetDist < 0.5f) return false
        out.rewind()
        out.moveTo(points[0].x, points[0].y)
        for (i in 1 until points.size) {
            if (cumLen[i] <= targetDist) {
                out.lineTo(points[i].x, points[i].y)
            } else {
                val segLen = (cumLen[i] - cumLen[i - 1]).coerceAtLeast(1e-4f)
                val frac = ((targetDist - cumLen[i - 1]) / segLen).coerceIn(0f, 1f)
                val tip = lerp(points[i - 1], points[i], frac)
                out.lineTo(tip.x, tip.y)
                break
            }
        }
        return true
    }

    private fun pointAtDistance(dist: Float): Offset {
        if (dist <= 0f) return from
        if (dist >= totalLen) return to
        for (i in 1 until points.size) {
            if (cumLen[i] >= dist) {
                val segLen = (cumLen[i] - cumLen[i - 1]).coerceAtLeast(1e-4f)
                val frac = ((dist - cumLen[i - 1]) / segLen).coerceIn(0f, 1f)
                return lerp(points[i - 1], points[i], frac)
            }
        }
        return to
    }
}

internal class ToolMotion {
    /** For users with animations turned off: each action sits at its target with no spring sway. */
    var isCalm = false
    var isMoving = false
        private set

    /** Where the tool is on the display, for the mascot's eyes. */
    var at by mutableStateOf<Offset?>(null)
        private set

    private var control: PhoneControl? = null
    private lateinit var place: PillPlace
    private var mascotAt: () -> Offset = { Offset.Zero }
    private val dp get() = place.density
    private var isOut = false
    private var stroke: PathWay? = null
    private var secondaryStroke: PathWay? = null

    /** Seconds since the current step began. */
    private var age = 0f
    private var keystroke = 0
    private var hasTouched = false

    private val x = Sprung()
    private val y = Sprung()
    private val secX = Sprung()
    private val secY = Sprung()

    /** The middle of the thread trails behind the tool, curving the thread naturally. */
    private val bellyX = Sprung()
    private val bellyY = Sprung()

    private val width = Sprung()
    private val height = Sprung()

    /** 1 is as round as it can be. */
    private val round = Sprung(1f)
    private val wall = Sprung()
    private val serif = Sprung()
    private val trail = Sprung()
    private val shown = Sprung()
    private val forms = listOf(width, height, round, wall, serif, trail, shown)

    /** Seconds since the owner cut the thread, and the tumbling tool's position/velocity. */
    private var cut = -1f
    private var fall = Offset.Zero
    private var fallSpeed = Offset.Zero
    private val loose = Sprung()

    private val outline = Path()
    private val thread = Path()
    private val secondaryThread = Path()
    private val trailPath = Path()
    private val secondaryTrailPath = Path()

    private val aheadSeconds: Float
        get() = (control?.lookAheadMs ?: PhoneControlMonitor.LOOK_AHEAD_MS.toInt()).coerceAtLeast(0) / 1000f

    private val anchor: Offset
        get() = mascotAt()

    private val spot: Offset
        get() = control?.target?.let { Offset(it.x, it.y) } ?: when (control?.deed) {
            // Do not point at an arbitrary area when no target coordinates exist.
            PhoneDeed.TAPPING, PhoneDeed.TYPING -> anchor + Offset(0f, 56 * dp)
            else -> Offset(place.width / 2f, place.displayHeight * 0.46f)
        }

    private val isWorking get() = isOut && cut < 0f

    fun begin(next: PhoneControl?, place: PillPlace, mascotAt: () -> Offset) {
        this.place = place
        this.mascotAt = mascotAt
        if (next == control && next != null) return
        val prev = control
        val hasTool = next != null && next.deed !in WithoutTool
        control = next
        // Preserve running age when only `isExecuting` flips from true -> false on the same step.
        val sameStepFinished = prev != null && next != null && prev.step == next.step && prev.deed == next.deed
        if (!sameStepFinished) {
            age = 0f
            keystroke = 0
            hasTouched = false
        }
        when {
            next?.deed == PhoneDeed.STOPPED -> if (isWorking) cutLoose()
            hasTool -> {
                val hadSecondary = secondaryStroke != null
                stroke = strokeOf(next)
                secondaryStroke = secondaryStrokeOf(next)
                if (!isWorking) {
                    letOut()
                } else if (!hadSecondary && secondaryStroke != null) {
                    val start = anchor
                    secX.jump(start.x)
                    secY.jump(start.y)
                }
            }
        }
    }

    private fun letOut() {
        isOut = true
        cut = -1f
        val start = anchor
        x.jump(start.x)
        y.jump(start.y)
        secX.jump(start.x)
        secY.jump(start.y)
        bellyX.jump(start.x)
        bellyY.jump(start.y)
        forms.forEach { it.jump(0f) }
        round.jump(1f)
    }

    private fun cutLoose() {
        if (isCalm) {
            isOut = false
            return
        }
        cut = 0f
        fall = Offset(x.value, y.value)
        fallSpeed = Offset(x.speed * 0.3f, -260 * dp)
        // The remaining stub of thread reels smoothly back into the mascot.
        loose.jump(1f)
        loose.goal = 0f
    }

    private fun strokeOf(control: PhoneControl): PathWay? {
        val wide = place.width
        val high = place.displayHeight
        fun symbolic(fromX: Float, fromY: Float, toX: Float, toY: Float) =
            PathWay(
                listOf(Offset(fromX * wide, fromY * high), Offset(toX * wide, toY * high)),
                seconds = 0.32f,
                isReal = false,
            )
        return when (control.deed) {
            PhoneDeed.DRAGGING, PhoneDeed.ZOOMING -> {
                val pts = control.path?.map { Offset(it.x, it.y) }
                    ?.takeIf { it.size >= 2 }
                    ?: return null
                val seconds = (control.fingerMs ?: SWIPE_MS).coerceIn(20, 5_000) / 1000f
                val holdStart = (control.holdStartMs ?: 0).coerceIn(0, 3_000) / 1000f
                val holdEnd = (control.holdEndMs ?: 0).coerceIn(0, 2_000) / 1000f
                PathWay(
                    points = pts,
                    seconds = seconds,
                    isReal = true,
                    holdStartSeconds = holdStart,
                    holdEndSeconds = holdEnd,
                )
            }

            PhoneDeed.SCROLLING -> {
                val end = control.end
                val spot = spot
                val far = 64 * dp
                if (end != null) {
                    val seconds = (control.fingerMs ?: SWIPE_MS).coerceIn(1, 5_000) / 1000f
                    PathWay(listOf(spot, Offset(end.x, end.y)), seconds, isReal = true)
                } else {
                    // The finger goes against the content.
                    val way = when (control.direction) {
                        ScrollDirection.UP -> Offset(0f, far)
                        ScrollDirection.LEFT -> Offset(far, 0f)
                        ScrollDirection.RIGHT -> Offset(-far, 0f)
                        ScrollDirection.DOWN, null -> Offset(0f, -far)
                    }
                    PathWay(listOf(spot - way, spot + way), 0.4f, isReal = false)
                }
            }

            PhoneDeed.NAVIGATING -> when (control.global) {
                PhoneGlobalAction.BACK, null -> symbolic(0.01f, 0.5f, 0.26f, 0.5f)
                PhoneGlobalAction.HOME -> symbolic(0.5f, 0.985f, 0.5f, 0.72f)
                PhoneGlobalAction.RECENTS -> symbolic(0.5f, 0.985f, 0.5f, 0.58f)
                PhoneGlobalAction.NOTIFICATIONS -> symbolic(0.25f, 0.02f, 0.25f, 0.4f)
                PhoneGlobalAction.QUICK_SETTINGS -> symbolic(0.8f, 0.02f, 0.8f, 0.4f)
                PhoneGlobalAction.DISMISS_NOTIFICATION_SHADE -> symbolic(0.5f, 0.6f, 0.5f, 0.2f)
                // Not a finger stroke: the screen outline itself folds inward.
                PhoneGlobalAction.LOCK_SCREEN, PhoneGlobalAction.MEDIA_PLAY_PAUSE -> null
            }

            else -> null
        }
    }

    private fun secondaryStrokeOf(control: PhoneControl): PathWay? {
        if (control.deed != PhoneDeed.DRAGGING && control.deed != PhoneDeed.ZOOMING) return null
        val pts = control.secondaryPath?.map { Offset(it.x, it.y) }?.takeIf { it.size >= 2 } ?: return null
        val seconds = (control.fingerMs ?: SWIPE_MS).coerceIn(20, 5_000) / 1000f
        return PathWay(points = pts, seconds = seconds, isReal = true)
    }

    /** Returns whether the tool touched the display in this frame. */
    fun advance(seconds: Float): Boolean {
        if (!isOut) {
            isMoving = false
            at = null
            return false
        }
        age += seconds
        if (cut >= 0f) {
            advanceFall(seconds)
            return false
        }
        val control = control
        val isBusy = if (control == null || control.deed in WithoutTool) reelIn() else work(control)
        if (!isOut) {
            at = null
            isMoving = false
            return false
        }
        val origin = anchor
        if (isCalm) {
            x.jump()
            y.jump()
            secX.jump()
            secY.jump()
            bellyX.jump((origin.x + x.value) / 2f)
            bellyY.jump((origin.y + y.value) / 2f)
            forms.forEach { it.jump() }
        } else {
            val ahead = aheadSeconds
            val isOnItsWay = stroke != null && age > ahead && control?.deed !in WithoutTool
            val pull = when {
                control == null || control.deed in WithoutTool -> Reel
                isOnItsWay -> Follow
                else -> Travel
            }
            val steps = (seconds / STEP_SECONDS).toInt() + 1
            val part = seconds / steps
            repeat(steps) {
                x.advance(part, pull)
                y.advance(part, pull)
                if (secondaryStroke != null) {
                    secX.advance(part, pull)
                    secY.advance(part, pull)
                }
                bellyX.goal = (origin.x + x.value) / 2f
                bellyY.goal = (origin.y + y.value) / 2f
                bellyX.advance(part, Slack)
                bellyY.advance(part, Slack)
                forms.forEach { it.advance(part, Change) }
            }
        }
        at = if (secondaryStroke != null && control?.deed !in WithoutTool) {
            Offset((x.value + secX.value) / 2f, (y.value + secY.value) / 2f)
        } else {
            Offset(x.value, y.value)
        }
        val secResting = secondaryStroke == null || (secX.isResting(0.5f) && secY.isResting(0.5f))
        isMoving = isBusy ||
            !(listOf(x, y, bellyX, bellyY).all { it.isResting(0.5f) } && secResting && forms.all { it.isResting(0.01f) })

        val ahead = aheadSeconds
        val touches = !hasTouched && isBusy && when (control?.deed) {
            PhoneDeed.TAPPING, PhoneDeed.SCROLLING, PhoneDeed.DRAGGING, PhoneDeed.ZOOMING,
            PhoneDeed.NAVIGATING,
            -> age >= ahead
            PhoneDeed.OPENING -> age >= OPEN_SECONDS
            else -> false
        }
        if (touches) hasTouched = true
        return touches
    }

    private fun advanceFall(seconds: Float) {
        cut += seconds
        fallSpeed += Offset(0f, 5_200 * dp) * seconds
        fall += fallSpeed * seconds
        val steps = (seconds / STEP_SECONDS).toInt() + 1
        repeat(steps) { loose.advance(seconds / steps, Reel) }
        at = fall
        isMoving = true
        if (fall.y > place.displayHeight + 60 * dp && loose.isResting(0.01f)) {
            isOut = false
            at = null
        }
    }

    /** Sets the spring goals for this moment. Returns false once the step's animation is complete. */
    private fun work(control: PhoneControl): Boolean {
        val spot = spot
        val ahead = aheadSeconds
        stroke?.let { stroke ->
            // Symbolic scrolling (e.g. long scroll_node or initial scroll_collect) repeats smoothly
            // while the underlying scroll action is still executing.
            if (!isCalm && control.deed == PhoneDeed.SCROLLING && !stroke.isReal && control.isExecuting) {
                if (age <= ahead) {
                    goTo(stroke.from)
                    form(if (stroke.isUpright) 18f else 22f, if (stroke.isUpright) 22f else 18f, trail = 0f)
                } else {
                    val cycle = stroke.seconds + SCROLL_RETURN_SECONDS
                    val inCycle = (age - ahead) % cycle
                    if (inCycle <= stroke.seconds) {
                        goTo(stroke.at(inCycle))
                        form(if (stroke.isUpright) 18f else 44f, if (stroke.isUpright) 44f else 18f, trail = 1f)
                    } else {
                        goTo(stroke.from)
                        form(if (stroke.isUpright) 18f else 22f, if (stroke.isUpright) 22f else 18f, trail = 0f)
                    }
                }
                return true
            }

            goTo(if (isCalm) stroke.to else stroke.at(age - ahead))
            secondaryStroke?.let { sec ->
                val secPos = if (isCalm) sec.to else sec.at(age - ahead)
                secX.goal = secPos.x
                secY.goal = secPos.y
            }
            val isDown = age > ahead
            val isPathDeed = control.deed == PhoneDeed.DRAGGING || control.deed == PhoneDeed.ZOOMING
            if (isPathDeed) {
                // Keep a nimble circular contact dot on arbitrary curves, drag-and-drop, and pinch.
                val moving = age > ahead + stroke.holdStartSeconds &&
                    age < ahead + stroke.holdStartSeconds + stroke.seconds
                val dot = if (isDown) 20f else 15f
                form(dot, dot, round = 1f, trail = if (moving || age >= ahead + stroke.holdStartSeconds) 1f else 0f)
                return age < ahead + stroke.totalSeconds + 0.14f
            }
            val long = if (isDown) 44f else 22f
            form(
                width = if (stroke.isUpright) 18f else long,
                height = if (stroke.isUpright) long else 18f,
                trail = if (isDown) 1f else 0f,
            )
            return age < ahead + stroke.totalSeconds + 0.1f
        }
        when (control.deed) {
            PhoneDeed.TYPING -> {
                // Consistent keystroke cadence regardless of typed content.
                val strokes = if (isCalm) 0 else ((age - ahead) / 0.13f).toInt().coerceAtLeast(0)
                if (strokes != keystroke) {
                    keystroke = strokes
                    y.speed += 260 * dp
                }
                goTo(spot + Offset(if (isCalm) 0f else (strokes % 8 - 3.5f) * 8 * dp, 0f))
                form(5f, 32f, serif = 1f)
                return true
            }

            PhoneDeed.TAPPING -> {
                goTo(spot)
                val taps = (control.tapCount ?: 1).coerceIn(1, 3)
                val tapSpan = if (taps > 1) (taps - 1) * MULTI_TAP_INTERVAL_SECONDS + 0.05f else heldFor
                val across = if (age > ahead - 0.03f && age < ahead + tapSpan + 0.1f) 25f else 15f
                form(across, across)
                return age < ahead + tapSpan + RIPPLE_SECONDS
            }

            // Opening an app or folding the screen on lock.
            else -> {
                goTo(spot)
                form(48f, 48f, round = 0.6f, wall = if (age < OPEN_SECONDS) 25f else 3f)
                return age < OPEN_SECONDS + UNFOLD_SECONDS
            }
        }
    }

    private val heldFor get() = control?.fingerMs?.takeIf { it > 150 }?.let { it.coerceAtMost(5_000) / 1000f } ?: 0f

    private fun reelIn(): Boolean {
        val origin = anchor
        goTo(origin)
        secX.goal = origin.x
        secY.goal = origin.y
        form(12f, 12f)
        val left = hypot(x.value - origin.x, y.value - origin.y)
        // Once inside the 29dp radius of the mascot behind ControlPill, hide cleanly.
        if (isCalm || left < 18 * dp) {
            isOut = false
            secondaryStroke = null
        }
        return true
    }

    private fun goTo(to: Offset) {
        x.goal = to.x
        y.goal = to.y
    }

    private fun form(
        width: Float,
        height: Float,
        round: Float = 1f,
        wall: Float = min(width, height) / 2 + 1,
        serif: Float = 0f,
        trail: Float = 0f,
    ) {
        this.width.goal = width
        this.height.goal = height
        this.round.goal = round
        this.wall.goal = wall
        this.serif.goal = serif
        this.trail.goal = trail
        shown.goal = 1f
    }

    fun DrawScope.draw(color: Color, rim: Color) {
        if (!isOut) return
        val isCut = cut >= 0f
        if (!isCut) drawSignals(color, rim)
        val there = shown.value.coerceIn(0f, 1.2f)
        if (there < 0.02f) return

        val at = if (isCut) fall else Offset(x.value, y.value)
        traceThread(
            at = if (isCut) Offset(x.value, y.value) else at,
            there = there,
            part = if (isCut) loose.value.coerceIn(0f, 1f) else 1f,
        )
        for ((tone, stroke) in inks(color, rim)) {
            drawPath(thread, tone, style = Stroke(stroke, cap = StrokeCap.Round))
        }
        val sec = secondaryStroke
        if (!isCut && sec != null && control?.deed !in WithoutTool) {
            val secAt = Offset(secX.value, secY.value)
            traceStraightThread(secondaryThread, anchor, secAt, there)
            for ((tone, stroke) in inks(color, rim)) {
                drawPath(secondaryThread, tone, style = Stroke(stroke, cap = StrokeCap.Round))
            }
            val r = (width.value * dp * there / 2f).coerceAtLeast(1f)
            drawCircle(rim, r + RIM * dp, secAt)
            drawCircle(color, r, secAt)
        }
        rotate(if (isCut) cut * 240 else 0f, at) { drawTool(at, there, color, rim) }
    }

    private fun DrawScope.drawTool(at: Offset, there: Float, color: Color, rim: Color) {
        val half = height.value * dp / 2 * there
        val serifHalf = 7 * dp * serif.value * there
        traceTool(at, there)
        // Draw every rim first, then every core, so multi-part tools read as one continuous piece.
        for ((tone, stroke) in inks(color, rim)) {
            if (serif.value > 0.02f) {
                for (end in listOf(-half, half)) {
                    drawLine(tone, at + Offset(-serifHalf, end), at + Offset(serifHalf, end), stroke, StrokeCap.Round)
                }
            }
            if (tone == rim) {
                drawPath(outline, tone, style = Stroke(2 * RIM * dp, join = StrokeJoin.Round))
            } else {
                drawPath(outline, tone)
            }
        }
    }

    /** Target-anchored signals: contact rings/ripples, scroll/path ribbon trails, and unfolding frame. */
    private fun DrawScope.drawSignals(color: Color, rim: Color) {
        val control = control ?: return
        val stroke = stroke
        val ahead = aheadSeconds
        if (stroke != null && trail.value > 0.02f) {
            val fade = trail.value.coerceIn(0f, 1f)
            val isPathDeed = control.deed == PhoneDeed.DRAGGING || control.deed == PhoneDeed.ZOOMING
            val ribbonWidth = if (isPathDeed) 8f else 14f
            val ribbonAlpha = if (isPathDeed) fade * 0.36f else fade * 0.28f
            if (stroke.isMultiSegment) {
                if (stroke.traceTraveled(trailPath, age - ahead)) {
                    for ((tone, width) in listOf(rim to ribbonWidth + 2 * RIM, color to ribbonWidth)) {
                        drawPath(
                            trailPath,
                            tone,
                            alpha = ribbonAlpha,
                            style = Stroke(width * dp, cap = StrokeCap.Round, join = StrokeJoin.Round),
                        )
                    }
                }
            } else {
                for ((tone, width) in listOf(rim to ribbonWidth + 2 * RIM, color to ribbonWidth)) {
                    drawLine(
                        tone,
                        stroke.from,
                        Offset(x.value, y.value),
                        width * dp,
                        StrokeCap.Round,
                        alpha = ribbonAlpha,
                    )
                }
            }
            secondaryStroke?.let { sec ->
                if (sec.isMultiSegment) {
                    if (sec.traceTraveled(secondaryTrailPath, age - ahead)) {
                        for ((tone, width) in listOf(rim to ribbonWidth + 2 * RIM, color to ribbonWidth)) {
                            drawPath(
                                secondaryTrailPath,
                                tone,
                                alpha = ribbonAlpha,
                                style = Stroke(width * dp, cap = StrokeCap.Round, join = StrokeJoin.Round),
                            )
                        }
                    }
                } else {
                    for ((tone, width) in listOf(rim to ribbonWidth + 2 * RIM, color to ribbonWidth)) {
                        drawLine(
                            tone,
                            sec.from,
                            Offset(secX.value, secY.value),
                            width * dp,
                            StrokeCap.Round,
                            alpha = ribbonAlpha,
                        )
                    }
                }
            }
        }
        when {
            // Drag-and-drop start pickup progress arc and drop settle ring.
            control.deed == PhoneDeed.DRAGGING && stroke != null && !isCalm -> {
                val holdStart = stroke.holdStartSeconds
                val holdEnd = stroke.holdEndSeconds
                val moveEnd = ahead + holdStart + stroke.seconds
                if (holdStart > 0f && age >= ahead && age < ahead + holdStart) {
                    val part = ((age - ahead) / holdStart).coerceIn(0f, 1f)
                    ring(stroke.from, 26f, 0.3f, color, rim)
                    val box = 26 * dp
                    drawArc(
                        color,
                        -90f,
                        360f * part,
                        false,
                        stroke.from - Offset(box, box),
                        Size(2 * box, 2 * box),
                        style = Stroke(4 * dp, cap = StrokeCap.Round),
                    )
                } else if (holdEnd > 0f && age >= moveEnd && age < moveEnd + holdEnd) {
                    val part = ((age - moveEnd) / holdEnd).coerceIn(0f, 1f)
                    ring(stroke.to, lerp(28f, 14f, part), (1f - part * 0.5f), color, rim)
                }
            }

            // Without a target it would point at an empty area.
            control.deed == PhoneDeed.TAPPING && control.target != null -> {
                val taps = (control.tapCount ?: 1).coerceIn(1, 3)
                if (taps > 1 && !isCalm) {
                    if (age < ahead && ahead > 0f) {
                        val closed = age / ahead
                        ring(spot, lerp(44f, 13f, closed * closed), (age / 0.12f).coerceAtMost(1f), color, rim)
                    } else {
                        for (i in 0 until taps) {
                            val tStart = ahead + i * MULTI_TAP_INTERVAL_SECONDS
                            val gone = ((age - tStart) / RIPPLE_SECONDS).coerceIn(0f, 1f)
                            if (age >= tStart && gone < 1f) {
                                ring(spot, lerp(14f, 38f, easeOut(gone)), 1f - gone, color, rim)
                            }
                        }
                    }
                } else {
                    val lands = ahead + heldFor
                    if (age < ahead && ahead > 0f) {
                        // Closes in on the target, landing when the tap fires.
                        val closed = if (isCalm) 0.3f else age / ahead
                        ring(spot, lerp(44f, 13f, closed * closed), (age / 0.12f).coerceAtMost(1f), color, rim)
                    } else if (age < lands && heldFor > 0f) {
                        // Sweeps a progress arc while the finger stays pressed down.
                        val part = (age - ahead) / heldFor
                        ring(spot, 26f, 0.3f, color, rim)
                        val box = 26 * dp
                        drawArc(
                            color,
                            -90f,
                            360 * part,
                            false,
                            spot - Offset(box, box),
                            Size(2 * box, 2 * box),
                            style = Stroke(4 * dp, cap = StrokeCap.Round),
                        )
                    } else if (!isCalm) {
                        val gone = ((age - lands) / RIPPLE_SECONDS).coerceIn(0f, 1f)
                        ring(spot, lerp(14f, 40f, easeOut(gone)), 1 - gone, color, rim)
                        val later = ((age - lands - 0.09f) / RIPPLE_SECONDS).coerceIn(0f, 1f)
                        if (later > 0f) ring(spot, lerp(10f, 28f, easeOut(later)), (1 - later) * 0.6f, color, rim)
                    }
                }
            }

            isCalm -> Unit

            control.deed == PhoneDeed.OPENING -> unfold((age - OPEN_SECONDS) / UNFOLD_SECONDS, color, rim)

            control.global == PhoneGlobalAction.LOCK_SCREEN && ahead > 0f ->
                unfold(1 - age / ahead, color, rim)
        }
    }

    /** The outline of a tile at 0, expanding to the display edges at 1. */
    private fun DrawScope.unfold(part: Float, color: Color, rim: Color) {
        if (part <= 0f || part >= 1f) return
        val open = FastOutSlowInEasing.transform(part)
        val tile = 24 * dp
        val from = Offset(lerp(spot.x - tile, 0f, open), lerp(spot.y - tile, 0f, open))
        val to = Offset(lerp(spot.x + tile, size.width, open), lerp(spot.y + tile, size.height, open))
        val corner = CornerRadius(lerp(14 * dp, place.corner, open))
        val extent = Size(to.x - from.x, to.y - from.y)
        drawRoundRect(color, from, extent, corner, alpha = 0.14f * (1 - part))
        for ((tone, stroke) in inks(color, rim)) {
            drawRoundRect(tone, from, extent, corner, Stroke(stroke * 1.4f), alpha = 1 - part * part)
        }
    }

    private fun DrawScope.ring(center: Offset, radius: Float, alpha: Float, color: Color, rim: Color) {
        if (alpha <= 0f) return
        for ((tone, stroke) in inks(color, rim)) drawCircle(tone, radius * dp, center, alpha, Stroke(stroke))
    }

    private fun inks(color: Color, rim: Color) = listOf(rim to (THREAD + 2 * RIM) * dp, color to THREAD * dp)

    private fun easeOut(part: Float) = 1 - (1 - part) * (1 - part)

    /** Traces the curved thread from the mascot center out to the tool's edge. */
    private fun traceThread(at: Offset, there: Float, part: Float) {
        val from = anchor
        val middle = (from + at) / 2f
        val slack = Offset(bellyX.value, bellyY.value) - middle
        // Cap slack after long jumps across the display so the thread never folds back on itself.
        val most = (at - from).getDistance() * 0.16f
        val control = middle + slack * (2 * (most / slack.getDistance().coerceAtLeast(1f)).coerceAtMost(1f))
        val back = control - at
        val end = if (back.getDistance() < 1f) {
            at
        } else {
            val a = (width.value * dp * there / 2).coerceAtLeast(0.5f)
            val b = (height.value * dp * there / 2).coerceAtLeast(0.5f)
            at + back * (1 / hypot(back.x / a, back.y / b)).coerceAtMost(1f)
        }
        val turn = lerp(from, control, part)
        val tip = lerp(turn, lerp(control, end, part), part)
        thread.rewind()
        thread.moveTo(from.x, from.y)
        thread.quadraticTo(turn.x, turn.y, tip.x, tip.y)
    }

    private fun traceStraightThread(out: Path, from: Offset, at: Offset, there: Float) {
        val back = from - at
        val dist = back.getDistance()
        val end = if (dist < 1f) {
            at
        } else {
            val r = (width.value * dp * there / 2f).coerceAtLeast(0.5f)
            at + back * (r / dist).coerceAtMost(1f)
        }
        out.rewind()
        out.moveTo(from.x, from.y)
        out.lineTo(end.x, end.y)
    }

    private fun traceTool(at: Offset, there: Float) {
        val w = width.value.coerceAtLeast(0f) * dp * there
        val h = height.value.coerceAtLeast(0f) * dp * there
        val inside = wall.value.coerceAtLeast(1f) * dp * there
        outline.rewind()
        outline.fillType = PathFillType.EvenOdd
        trace(at, w, h)
        if (2 * inside < min(w, h) - dp) trace(at, w - 2 * inside, h - 2 * inside)
    }

    private fun trace(at: Offset, w: Float, h: Float) {
        val corner = min(w, h) / 2 * round.value.coerceIn(0f, 1f)
        for (index in 0 until POINTS_AROUND) {
            val angle = (index + 0.5f) * TURN / POINTS_AROUND
            val px = at.x + sign(cos(angle)) * (w / 2 - corner) + corner * cos(angle)
            val py = at.y + sign(sin(angle)) * (h / 2 - corner) + corner * sin(angle)
            if (index == 0) outline.moveTo(px, py) else outline.lineTo(px, py)
        }
        outline.close()
    }

    private companion object {
        val WithoutTool = setOf(PhoneDeed.LOOKING, PhoneDeed.THINKING, PhoneDeed.STOPPED)
        const val TURN = 2 * PI.toFloat()
        const val THREAD = 2.5f
        const val RIM = 1.25f
        const val POINTS_AROUND = 84
        const val STEP_SECONDS = 0.004f

        /** Default swipe duration when the action does not specify one. */
        const val SWIPE_MS = 300
        const val MULTI_TAP_INTERVAL_SECONDS = 0.115f
        const val SCROLL_RETURN_SECONDS = 0.30f
        const val RIPPLE_SECONDS = 0.42f
        const val OPEN_SECONDS = 0.28f
        const val UNFOLD_SECONDS = 0.55f

        /** Arrives before the finger lands. */
        val Travel = Bounce(0.82f, 480f)

        /** Closely tracks a moving finger. */
        val Follow = Bounce(1f, 2_600f)
        val Change = Bounce(0.6f, 800f)
        val Slack = Bounce(0.45f, 170f)
        val Reel = Bounce(1f, 420f)
    }
}
