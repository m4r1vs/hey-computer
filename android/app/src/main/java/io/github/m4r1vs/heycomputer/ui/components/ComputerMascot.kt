package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.AnimationVector
import androidx.compose.animation.core.TwoWayConverter
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.FloatState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.isSpecified
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.util.lerp
import androidx.graphics.shapes.RoundedPolygon
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.hypot
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.random.Random
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/**
 * A [delay] that does not end while the window is hidden, for what goes on without an end. There are no frames
 * then, and so nobody to do it for, but time alone would wake the phone up again and again.
 */
internal suspend fun pause(millis: Long) {
    delay(millis)
    withFrameNanos { }
}

/** What the eyes do while nothing asks for their attention. */
internal enum class Pastime {
    NONE,

    /** A glance here and there, and more often than elsewhere down to the input bar. */
    GLANCE_AROUND,

    /** Line by line, as if a list was read again, and then up: really nothing. */
    READ_AGAIN,
}

/**
 * What Computer notices, and how it takes it. A finger on it comes first, then its own reaction, a finger
 * anywhere else, [attention], and only then its [pastime]. All positions are in the root.
 */
@Stable
internal class MascotState(
    private val scope: CoroutineScope,
    /** How much the eyes turn to the side for something far below, where its place would hardly show. */
    private val sideways: Float = 1f,
) {
    /** Where it is. */
    var bounds by mutableStateOf<() -> Rect>({ Rect.Zero })

    /** What it is about, when nothing happens to it. */
    var mood by mutableStateOf(Mood.CALM)
    var attention by mutableStateOf<(() -> Offset?)?>(null)
    var pastime by mutableStateOf(Pastime.NONE)

    /** How loud it is, from 0 to 1, for [Mood.LISTENING]. */
    var level by mutableStateOf<() -> Float>({ 0f })

    /** Where the screen is touched, or was a moment ago. */
    var finger by mutableStateOf<Offset?>(null)
        private set
    private var isPressed by mutableStateOf(false)
    private var isBumped by mutableStateOf(false)
    private var reaction by mutableStateOf<Beat?>(null)
    private var glance by mutableStateOf(Offset.Zero)

    /** How far its eyes are open. At 0 there is no face, only a shape. */
    val eyes = Animatable(1f)

    /** Goes up with everything that happens. */
    private var news by mutableIntStateOf(0)

    /**
     * Nothing happened for a while. It still blinks and has a look now and then, but in between it is as still as
     * the screen, which would otherwise be drawn anew in every frame for as long as it is there.
     */
    var isResting by mutableStateOf(false)
        private set

    var shape by mutableStateOf(CalmShapes.first())
        private set
    var isShapeUrgent = false
        private set
    var pops by mutableIntStateOf(0)
        private set

    /** Where it was touched last, in units of its size. */
    var pressPoint by mutableStateOf(Offset.Zero)
        private set
    val press: Float get() = if (isPressed || isBumped) 1f else 0f

    private val patience = Patience()
    private var reacting: Job? = null
    private var bumping: Job? = null
    private var forgetting: Job? = null

    val face: Mood get() = if (isPressed) Mood.BRACED else reaction?.mood ?: mood
    val loudness: Float get() = if (face == Mood.LISTENING) level().coerceIn(0f, 1f) else 0f
    val gaze: Gaze
        get() {
            val touched = finger
            val reacts = reaction
            if (touched != null && (isPressed || reacts == null)) {
                val point = inUnits(touched)
                return Gaze(point, near = (1.7f - 2f * point.getDistance()).coerceIn(0f, 1f))
            }
            if (reacts != null) return reacts.gaze
            val noticed = attention?.invoke() ?: return Gaze(glance)
            return Gaze(inUnits(noticed).let { Offset(it.x * sideways, it.y) })
        }

    private fun inUnits(position: Offset): Offset {
        val place = bounds()
        return if (place.isEmpty) Offset.Zero else (position - place.center) / place.width
    }

    /** It looks there, and minds it if that is on itself. */
    fun touch(position: Offset, isOnIt: Boolean = inUnits(position).getDistance() < TOUCH_RADIUS): Boolean {
        forgetting?.cancel()
        finger = position
        isPressed = isOnIt
        if (isOnIt) pressPoint = inUnits(position)
        return isOnIt
    }

    fun drag(position: Offset) {
        finger = position
        if (!isPressed) return
        val point = inUnits(position)
        if (point.getDistance() < TOUCH_RADIUS) pressPoint = point else isPressed = false
    }

    fun release() {
        if (isPressed) {
            isPressed = false
            changeShape(PokedShapes)
            react(patience.poke(System.nanoTime() / 1_000_000))
        }
        forgetting?.cancel()
        forgetting = scope.launch {
            delay(700)
            finger = null
        }
    }

    /** Something happened around it, which it may not show. */
    fun wake() {
        news++
        isResting = false
    }

    /** Lets it rest when nothing happened for [REST_AFTER_MS]. */
    suspend fun restWhenQuiet() {
        snapshotFlow { listOf(news, face, finger) }.collectLatest {
            isResting = false
            delay(REST_AFTER_MS)
            isResting = true
        }
    }

    /** The next shape, along with a beat of something else. */
    fun beat() = changeShape(LivelyShapes)

    fun greet() = react(Reactions.Greeting)

    /** Something worked out. */
    fun cheer(beats: List<Beat> = Reactions.Cheer) {
        pops++
        changeShape(HappyShapes)
        react(beats)
    }

    /** Pushed from below, where the input bar is. Unlike a poke it is no offence, however often it happens. */
    fun nudge(beats: List<Beat> = Reactions.Nudged) {
        pressPoint = Offset(0f, TOUCH_RADIUS)
        changeShape(PokedShapes)
        react(beats)
        bumping?.cancel()
        isBumped = true
        bumping = scope.launch {
            delay(BUMP_MS)
            isBumped = false
        }
    }

    fun react(beats: List<Beat>) {
        reacting?.cancel()
        reacting = scope.launch {
            for (beat in beats) {
                reaction = beat
                delay(beat.millis)
            }
            reaction = null
        }
    }

    private fun changeShape(shapes: List<RoundedPolygon>, isUrgent: Boolean = true) {
        isShapeUrgent = isUrgent
        shape = shapes[(shapes.indexOf(shape) + 1) % shapes.size]
    }

    suspend fun drift() {
        while (true) {
            pause(DRIFT_MS)
            if (!isResting && reaction == null && !isPressed) changeShape(CalmShapes, isUrgent = false)
        }
    }

    suspend fun passTime() {
        glance = Offset.Zero
        when (pastime) {
            Pastime.NONE -> Unit

            Pastime.GLANCE_AROUND -> while (true) {
                pause(Random.nextLong(1_500, 3_400) * if (isResting) RARELY else 1)
                glance = Glances.random()
                pause(Random.nextLong(700, 1_300))
                glance = Offset.Zero
            }

            Pastime.READ_AGAIN -> while (true) {
                for (line in 0..1) {
                    for (word in -3..3 step 2) {
                        glance = Offset(word * 0.3f, 0.05f + line * 0.4f)
                        pause(260)
                    }
                }
                glance = Offset.Zero
                pause(if (isResting) RARE_LOOK_MS else 1_100L)
            }
        }
    }

    private companion object {
        val Glances = listOf(
            Offset(-0.8f, -0.1f),
            Offset(0.8f, -0.15f),
            Offset(0.45f, -0.6f),
            Offset(-0.2f, 1.2f),
            Offset(0.25f, 1.2f),
        )

        /** Of its size. */
        const val TOUCH_RADIUS = 0.5f

        const val DRIFT_MS = 5_200L
        const val BUMP_MS = 130L

        /** Long enough for one change of the shape. */
        const val REST_AFTER_MS = 6_000L

        /** So many times longer than usual it waits for its next glance while it rests. */
        const val RARELY = 4
    }
}

@Composable
internal fun rememberMascotState(sideways: Float = 1f): MascotState {
    val scope = rememberCoroutineScope()
    return remember { MascotState(scope, sideways) }
}

/**
 * [mascot] sees each touch in here before the one who gets it, and leaves it to them. Without [canPoke] it only
 * looks there, for a place where something else covers a part of it.
 */
internal fun Modifier.watchedBy(mascot: MascotState, canPoke: Boolean = true): Modifier =
    pointerInput(mascot, canPoke) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            if (canPoke) mascot.touch(down.position) else mascot.touch(down.position, isOnIt = false)
            while (true) {
                val change = awaitPointerEvent(PointerEventPass.Initial).changes.find { it.id == down.id }
                if (change == null || !change.pressed) break
                mascot.drag(change.position)
            }
            mascot.release()
        }
    }

/**
 * While someone writes, it follows the [caret], and now and then looks up to see whether they are done. A
 * [text] that is there from the start is no news.
 */
@Composable
internal fun MascotReadsAlong(mascot: MascotState, text: String, isWriting: Boolean, caret: () -> Offset?) {
    val known = remember(mascot) { text }
    LaunchedEffect(mascot, text, isWriting) {
        mascot.wake()
        mascot.attention = null
        if (!isWriting && (text.isBlank() || text == known)) return@LaunchedEffect
        mascot.attention = caret
        delay(2_400)
        mascot.attention = null
        // Without animations, it only looks at what happens.
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        while (isWriting) {
            pause(if (mascot.isResting) RARE_LOOK_MS else 1_600L)
            mascot.attention = caret
            pause(1_800)
            mascot.attention = null
        }
    }
}

/**
 * The eyes of the app's icon with a will of their own. This only draws them: whoever shows it tells [state]
 * about touches. It rests unless it [isAwake], for a place that something else may cover.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ComputerMascot(
    state: MascotState,
    modifier: Modifier = Modifier,
    isAwake: Boolean = true,
    /** Another color, by how much of it. */
    tint: Color = Color.Unspecified,
    tinted: () -> Float = { 0f },
) {
    val motion = MaterialTheme.motionScheme
    // The look goes ahead and the brows come late. In between, the whole face leans after the look.
    val pupils = follow(Offset.VectorConverter, PupilSpring) { state.gaze.point }
    val brows = follow(Offset.VectorConverter, BrowSpring) { state.gaze.point }
    val lean = follow(Offset.VectorConverter, motion.slowSpatialSpec()) { state.gaze.point }
    val near = follow(Float.VectorConverter, motion.defaultEffectsSpec()) { state.gaze.near }

    val liftLeft = follow(Float.VectorConverter, motion.defaultSpatialSpec()) { state.face.liftLeft }
    val liftRight = follow(Float.VectorConverter, motion.defaultSpatialSpec()) { state.face.liftRight }
    val frown = follow(Float.VectorConverter, motion.defaultSpatialSpec()) { state.face.frown }
    val open = follow(Float.VectorConverter, motion.fastSpatialSpec()) { state.face.open }
    val tilt = follow(Float.VectorConverter, motion.slowSpatialSpec()) { state.face.tilt }
    val press = follow(Float.VectorConverter, motion.fastSpatialSpec()) { state.press }
    val loudness = follow(Float.VectorConverter, motion.fastSpatialSpec()) { state.loudness }

    val pop = remember { Animatable(0f) }
    val known = remember { state.pops }
    LaunchedEffect(state.pops) {
        // A push, not a new size: it comes back by itself, also out of the middle of the last one.
        if (state.pops != known) pop.animateTo(0f, motion.defaultSpatialSpec(), initialVelocity = 8f)
    }

    var body by remember { mutableStateOf(BodyMorph(outline(state.shape), outline(state.shape))) }
    LaunchedEffect(state.shape) {
        val next = BodyMorph(from = body.now(), to = outline(state.shape))
        body = next
        // On its own it changes too slowly for anyone to be drawn away by it, which no spring of the scheme does.
        next.progress.animateTo(1f, if (state.isShapeUrgent) motion.defaultSpatialSpec() else spring(0.8f, 14f))
    }

    val blink = remember { Animatable(1f) }
    LaunchedEffect(state, isAwake) {
        // It may have been about to blink.
        blink.snapTo(1f)
        // Without animations, it only looks at what happens.
        if (!isAwake || currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        launch { state.drift() }
        while (true) {
            pause(Random.nextLong(2_600, 4_800))
            repeat(if (Random.nextInt(5) == 0) 2 else 1) {
                blink.animateTo(0.06f, tween(80))
                blink.animateTo(1f, tween(150))
            }
        }
    }
    LaunchedEffect(state) { state.restWhenQuiet() }
    LaunchedEffect(state, state.pastime, isAwake) {
        if (!isAwake || currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        state.passTime()
    }

    val turned = rememberTurn(isTurning = isAwake && !state.isResting)
    val color = MaterialTheme.colorScheme.computerBody
    val path = remember { Path() }
    val browPaths = remember { browPaths() }

    Canvas(modifier) {
        val unit = size.minDimension
        // Slightly below its middle, so that a finger right on it pushes it down.
        val pushedTo = state.pressPoint - Offset(0f, 0.12f)
        val pushedDegrees = atan2(pushedTo.y, pushedTo.x) * DEGREES
        val away = pushedTo / pushedTo.getDistance().coerceAtLeast(0.01f) * (-0.035f * press.value)
        val leaning = look(lean.value, 0.6f)
        val bodyLean = leaning * 0.018f + away
        val scale = 1f + 0.13f * pop.value + 0.07f * loudness.value

        withTransform({
            scale(scale, scale)
            translate(bodyLean.x * unit, bodyLean.y * unit)
            rotate(pushedDegrees)
            scale(1f - 0.13f * press.value, 1f + 0.07f * press.value)
            rotate(-pushedDegrees)
        }) {
            val spin = turned.floatValue * 360f
            val dent = 0.09f * press.value * (state.pressPoint.getDistance() * 2f).coerceIn(0f, 1f)
            rotate(spin) {
                body.toPath(path, center, unit, dent, (pushedDegrees - spin) / DEGREES)
                drawPath(path, if (tint.isSpecified) lerp(color, tint, tinted().coerceIn(0f, 1f)) else color)
            }
        }

        // The face lies in front of the body, so it goes further. It is the app's icon: it is moved, never bent.
        val faceLean = leaning * 0.05f + away
        withTransform({
            scale(scale, scale)
            translate(faceLean.x * unit, faceLean.y * unit - pop.value * 0.03f * unit)
            rotate(tilt.value + leaning.x * 3.5f)
            val glyph = unit * EYES_WIDTH / Glyph.width
            translate(center.x, center.y)
            scale(glyph, glyph, Offset.Zero)
            translate(-Glyph.center.x, -Glyph.center.y)
        }) {
            val nearness = near.value.coerceIn(0f, 1f)
            for (eye in 0..1) {
                // From the middle of the face for what is far away, so that the eyes are parallel; from the eye
                // itself for a finger right in front of it.
                val from = (EyeCenters[eye] - Glyph.center) * (EYES_WIDTH / Glyph.width * nearness)
                drawEye(
                    eye = eye,
                    brow = browPaths[eye],
                    pupil = look(pupils.value - from, lerp(0.45f, 0.16f, nearness)),
                    brows = look(brows.value),
                    open = (open.value * blink.value).coerceIn(0.05f, 1.1f),
                    lift = (if (eye == 0) liftLeft.value else liftRight.value) + 60f * loudness.value,
                    frown = frown.value,
                    lid = state.eyes.value,
                )
            }
        }
    }
}

/** Its slow turn, in whole turns. It comes to a stop and gets going again so slowly that neither catches the eye. */
@Composable
private fun rememberTurn(isTurning: Boolean): FloatState {
    val turned = remember { mutableFloatStateOf(0f) }
    val speed = remember { mutableFloatStateOf(if (isTurning) 1f else 0f) }
    LaunchedEffect(isTurning) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        var last = withInfiniteAnimationFrameMillis { it }
        while (isTurning || speed.floatValue > 0.02f) {
            withInfiniteAnimationFrameMillis { now ->
                // Not further for a time without frames.
                val passed = (now - last).coerceAtMost(50L).toFloat()
                last = now
                val wanted = if (isTurning) 1f else 0f
                speed.floatValue += (wanted - speed.floatValue) * (1f - exp(-passed / TURN_EASE_MS))
                turned.floatValue = (turned.floatValue + speed.floatValue * passed / TURN_MS) % 1f
            }
        }
    }
    return turned
}

/** The direction to [point], 1 long at most: it gets there slowly, so that near things still make a difference. */
private fun look(point: Offset, ease: Float = 0.45f): Offset = point / sqrt(point.getDistanceSquared() + ease * ease)

/** Goes on from where it is and as fast as it is, however often [target] changes; only reading it redraws. */
@Composable
private fun <T, V : AnimationVector> follow(
    converter: TwoWayConverter<T, V>,
    spec: AnimationSpec<T>,
    target: () -> T,
): State<T> {
    val value = remember { Animatable(target(), converter) }
    LaunchedEffect(value) {
        snapshotFlow(target).collect { launch { value.animateTo(it, spec) } }
    }
    return value.asState()
}

/**
 * From one outline to another, as distances from the middle. Unlike a `Morph`, it can be left halfway for a
 * third outline, which each poke does.
 */
private class BodyMorph(private val from: FloatArray, private val to: FloatArray) {
    val progress = Animatable(0f)

    fun now() = FloatArray(from.size) { radius(it) }

    /**
     * Over a round one in between: two rhythms of lobes at once would cancel each other out here and there, and
     * look like a dent.
     */
    private fun radius(index: Int): Float {
        val old = (1f - progress.value * 1.8f).coerceIn(0f, 1f)
        val new = ((progress.value - 0.25f) / 0.75f).coerceIn(0f, 1.4f)
        return (MEAN_RADIUS + old * (from[index] - MEAN_RADIUS) + new * (to[index] - MEAN_RADIUS)).coerceIn(0.3f, 0.6f)
    }

    /** With a [dent] at the angle [dentAt]. */
    fun toPath(path: Path, center: Offset, unit: Float, dent: Float, dentAt: Float) {
        fun point(index: Int): Offset {
            val angle = index % STEPS * STEP
            val distance = (angle - dentAt).let { abs(atan2(sin(it), cos(it))) } / 0.5f
            val radius = (radius(index % STEPS) - dent * exp(-distance * distance)) * unit
            return center + Offset(cos(angle), sin(angle)) * radius
        }
        path.rewind()
        var last = point(0)
        val start = (point(STEPS - 1) + last) / 2f
        path.moveTo(start.x, start.y)
        for (index in 1..STEPS) {
            val next = point(index)
            val middle = (last + next) / 2f
            path.quadraticTo(last.x, last.y, middle.x, middle.y)
            last = next
        }
        path.close()
    }
}

/** The shapes have the same mean radius, so that a morph moves its mass around instead of adding some. */
private fun outline(shape: RoundedPolygon): FloatArray = Outlines.getOrPut(shape) {
    val points = shape.cubics.flatMap { cubic ->
        (0 until 24).map {
            val t = it / 24f
            val s = 1 - t
            val x = s * s * s * cubic.anchor0X + 3 * s * s * t * cubic.control0X +
                3 * s * t * t * cubic.control1X + t * t * t * cubic.anchor1X - shape.centerX
            val y = s * s * s * cubic.anchor0Y + 3 * s * s * t * cubic.control0Y +
                3 * s * t * t * cubic.control1Y + t * t * t * cubic.anchor1Y - shape.centerY
            atan2(y, x).let { angle -> if (angle < 0) angle + TURN else angle } to hypot(x, y)
        }
    }.sortedBy { it.first }
    var after = 0
    val radii = FloatArray(STEPS) { index ->
        val angle = index * STEP
        while (after < points.size && points[after].first < angle) after++
        val (nextAngle, nextRadius) = points[after % points.size]
        val (lastAngle, lastRadius) = points[(after + points.size - 1) % points.size]
        val gap = (nextAngle - lastAngle + TURN) % TURN
        val part = if (gap < 1e-5f) 0f else ((angle - lastAngle + TURN) % TURN / gap).coerceIn(0f, 1f)
        lerp(lastRadius, nextRadius, part)
    }
    val mean = radii.average().toFloat()
    FloatArray(STEPS) { radii[it] / mean * MEAN_RADIUS }
}

private val Outlines = HashMap<RoundedPolygon, FloatArray>()

/** Nearly round, for the time in which nothing happens. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val CalmShapes = listOf(MaterialShapes.Cookie9Sided, MaterialShapes.Cookie12Sided, MaterialShapes.Cookie7Sided)

/** For each beat of listening another one, and all of them with room for the eyes. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val LivelyShapes = listOf(
    MaterialShapes.Cookie9Sided,
    MaterialShapes.Pentagon,
    MaterialShapes.Sunny,
    MaterialShapes.Cookie6Sided,
    MaterialShapes.Cookie12Sided,
    MaterialShapes.Cookie7Sided,
)

/** Each clearly another one than the last, and still round enough for the eyes to stay inside. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val PokedShapes = listOf(MaterialShapes.Cookie6Sided, MaterialShapes.Sunny, MaterialShapes.Pentagon)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val HappyShapes = listOf(MaterialShapes.Sunny)

private const val STEPS = 240
private const val TURN = (2 * PI).toFloat()
private const val STEP = TURN / STEPS
private const val DEGREES = (180 / PI).toFloat()
/** How long it is between two looks at the same thing while it rests. */
private const val RARE_LOOK_MS = 14_000L
private const val TURN_MS = 40_000f
private const val TURN_EASE_MS = 350f
private const val MEAN_RADIUS = 0.46f
