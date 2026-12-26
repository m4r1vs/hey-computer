package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.AnimationVector
import androidx.compose.animation.core.TwoWayConverter
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.unit.toSize
import androidx.compose.ui.util.lerp
import androidx.graphics.shapes.RoundedPolygon
import io.github.m4r1vs.heycomputer.ui.components.rememberBeatClock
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
import kotlinx.coroutines.launch

/**
 * What the face does beside looking somewhere. The brows go up by units of the glyph, [frown] turns their
 * inner ends down, [open] is the height of the pupils, [tilt] turns the whole face.
 */
private enum class Mood(
    val liftLeft: Float = 0f,
    val liftRight: Float = 0f,
    val frown: Float = 0f,
    val open: Float = 1f,
    val tilt: Float = 0f,
) {
    ASLEEP(liftLeft = -30f, liftRight = -30f, open = 0.07f),
    CALM,
    READING(liftLeft = 14f, liftRight = 14f),
    BRACED(liftLeft = -40f, liftRight = -40f, frown = 5f, open = 0.62f),
    SURPRISED(liftLeft = 104f, liftRight = 104f, frown = -3f),
    HAPPY(liftLeft = 112f, liftRight = 112f, frown = -5f),

    /** The eyes closed in contentment, which is as much of a smile as the glyph can do. */
    BEAMING(liftLeft = 96f, liftRight = 96f, frown = -7f, open = 0.07f),
    OFFENDED(liftLeft = -62f, liftRight = -40f, frown = 15f, open = 0.5f, tilt = 3f),
    SULKING(liftLeft = -46f, liftRight = 6f, frown = 9f, open = 0.55f, tilt = -5f),
    PUZZLED(liftLeft = -34f, liftRight = 100f, frown = 3f, tilt = -9f),
}

/** Where it looks, from its middle in units of its size. The eyes turn inwards for what is [near]. */
private class Gaze(val point: Offset, val near: Float = 0f)

/**
 * What Computer notices, and how it takes it. A touch on it comes first, then its own reaction, a finger
 * anywhere else, [attention], and only then its own glances.
 */
@Stable
internal class MascotState(private val scope: CoroutineScope) {
    /** In the root, as all the other positions. */
    var bounds by mutableStateOf(Rect.Zero)

    /** What it should look at while nobody touches the screen. */
    var attention by mutableStateOf<Offset?>(null)

    /** It looks for something that is not there. */
    var isPuzzled by mutableStateOf(false)

    /** Where the screen is touched, or was a moment ago. */
    var finger by mutableStateOf<Offset?>(null)
        private set
    private var isPressed by mutableStateOf(false)
    private var reaction by mutableStateOf<Pair<Mood, Gaze>?>(null)
    private var glance by mutableStateOf(Offset.Zero)

    var shape by mutableStateOf(CalmShapes.first())
        private set
    var isShapeUrgent = false
        private set
    var pops by mutableIntStateOf(0)
        private set

    /** Where it was touched last, in units of its size. */
    var pressPoint by mutableStateOf(Offset.Zero)
        private set
    val press: Float get() = if (isPressed) 1f else 0f

    private var pokes = 0
    private var lastPokeMs = 0L
    private var reacting: Job? = null
    private var forgetting: Job? = null

    private val mood: Mood
        get() = when {
            isPressed -> Mood.BRACED
            reaction != null -> checkNotNull(reaction).first
            attention != null -> Mood.READING
            isPuzzled -> Mood.PUZZLED
            else -> Mood.CALM
        }
    private val gaze: Gaze
        get() {
            val touched = finger
            val noticed = attention
            val reacts = reaction
            return when {
                touched != null && (isPressed || reacts == null) -> {
                    val point = inUnits(touched)
                    Gaze(point, near = (1.7f - 2f * point.getDistance()).coerceIn(0f, 1f))
                }
                reacts != null -> reacts.second
                // The line of text is far below: without the factor, its length would hardly turn the eyes.
                noticed != null -> Gaze(inUnits(noticed).let { Offset(it.x * 1.7f, it.y) })
                else -> Gaze(glance)
            }
        }

    val gazePoint get() = gaze.point
    val gazeNear get() = gaze.near
    val liftLeft get() = mood.liftLeft
    val liftRight get() = mood.liftRight
    val frown get() = mood.frown
    val open get() = mood.open
    val tilt get() = mood.tilt

    private fun inUnits(position: Offset) =
        if (bounds.isEmpty) Offset.Zero else (position - bounds.center) / bounds.width

    fun touch(position: Offset): Boolean {
        forgetting?.cancel()
        finger = position
        val point = inUnits(position)
        isPressed = point.getDistance() < TOUCH_RADIUS
        if (isPressed) pressPoint = point
        return isPressed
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
            poked()
        }
        forgetting = scope.launch {
            delay(700)
            finger = null
        }
    }

    private fun poked() {
        val now = System.nanoTime() / 1_000_000
        pokes = if (now - lastPokeMs < PATIENCE_MS) pokes + 1 else 1
        lastPokeMs = now
        changeShape(PokedShapes)
        react {
            if (pokes < OFFENDED_AT) {
                reaction = Mood.SURPRISED to AtYou
                delay(1_100)
            } else {
                reaction = Mood.OFFENDED to AtYou
                delay(1_500)
                // It has said what it thinks of that.
                reaction = Mood.SULKING to Gaze(Offset(0.9f, -0.25f))
                delay(1_500)
            }
        }
    }

    fun greet() = react {
        reaction = Mood.ASLEEP to AtYou
        delay(450)
        reaction = Mood.HAPPY to AtYou
        delay(800)
    }

    fun cheer() {
        pops++
        changeShape(HappyShapes)
        react {
            reaction = Mood.BEAMING to AtYou
            delay(650)
            reaction = Mood.HAPPY to AtYou
            delay(900)
        }
    }

    private fun react(sequence: suspend () -> Unit) {
        reacting?.cancel()
        reacting = scope.launch {
            sequence()
            reaction = null
        }
    }

    private fun changeShape(shapes: List<RoundedPolygon>, isUrgent: Boolean = true) {
        isShapeUrgent = isUrgent
        shape = shapes[(shapes.indexOf(shape) + 1) % shapes.size]
    }

    suspend fun drift() {
        while (true) {
            delay(5_200)
            if (reaction == null && !isPressed) changeShape(CalmShapes, isUrgent = false)
        }
    }

    suspend fun glanceAround() {
        glance = Offset.Zero
        while (true) {
            delay(Random.nextLong(1_500, 3_400))
            // Down to the composer more often than elsewhere: that is where to go on.
            glance = Glances.random()
            delay(Random.nextLong(700, 1_300))
            glance = Offset.Zero
        }
    }

    /** Line by line, as if the list was read again, and then up: really nothing. */
    suspend fun readAgain() {
        while (true) {
            for (line in 0..1) {
                for (word in -3..3 step 2) {
                    glance = Offset(word * 0.3f, 0.05f + line * 0.4f)
                    delay(260)
                }
            }
            glance = Offset.Zero
            delay(1_100)
        }
    }

    private companion object {
        val AtYou = Gaze(Offset.Zero)
        val Glances = listOf(
            Offset(-0.8f, -0.1f),
            Offset(0.8f, -0.15f),
            Offset(0.45f, -0.6f),
            Offset(-0.2f, 1.2f),
            Offset(0.25f, 1.2f),
        )

        /** Of its size. */
        const val TOUCH_RADIUS = 0.5f
        const val PATIENCE_MS = 2_200L
        const val OFFENDED_AT = 3
    }
}

@Composable
internal fun rememberMascotState(): MascotState {
    val scope = rememberCoroutineScope()
    return remember { MascotState(scope) }
}

/** The eyes of the app's icon with a will of their own. They only watch: the screen passes the touches on. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun Mascot(state: MascotState, modifier: Modifier = Modifier) {
    val motion = MaterialTheme.motionScheme
    // The springs of `ComputerEyes`, so that both are the same creature: the look goes ahead, the brows
    // come late and swing. In between, the whole face leans after the look.
    val pupils = follow(Offset.VectorConverter, spring(0.6f, 300f)) { state.gazePoint }
    val brows = follow(Offset.VectorConverter, spring(0.42f, 170f)) { state.gazePoint }
    val face = follow(Offset.VectorConverter, motion.slowSpatialSpec()) { state.gazePoint }
    val near = follow(Float.VectorConverter, motion.defaultEffectsSpec()) { state.gazeNear }

    val liftLeft = follow(Float.VectorConverter, motion.defaultSpatialSpec()) { state.liftLeft }
    val liftRight = follow(Float.VectorConverter, motion.defaultSpatialSpec()) { state.liftRight }
    val frown = follow(Float.VectorConverter, motion.defaultSpatialSpec()) { state.frown }
    val open = follow(Float.VectorConverter, motion.fastSpatialSpec()) { state.open }
    val tilt = follow(Float.VectorConverter, motion.slowSpatialSpec()) { state.tilt }
    val press = follow(Float.VectorConverter, motion.fastSpatialSpec()) { state.press }

    val pop = remember { Animatable(0f) }
    LaunchedEffect(state.pops) {
        // A push, not a new size: it comes back by itself, also out of the middle of the last one.
        if (state.pops > 0) pop.animateTo(0f, motion.defaultSpatialSpec(), initialVelocity = 8f)
    }

    var body by remember { mutableStateOf(BodyMorph(outline(state.shape), outline(state.shape))) }
    LaunchedEffect(state.shape) {
        val next = BodyMorph(from = body.now(), to = outline(state.shape))
        body = next
        // On its own it changes too slowly for anyone to be drawn away by it, which no spring of the scheme does.
        next.progress.animateTo(1f, if (state.isShapeUrgent) motion.defaultSpatialSpec() else spring(0.8f, 14f))
    }

    val blink = remember { Animatable(1f) }
    LaunchedEffect(state) {
        // Without animations, it only looks at what happens.
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        launch { state.drift() }
        while (true) {
            delay(Random.nextLong(2_600, 4_800))
            repeat(if (Random.nextInt(5) == 0) 2 else 1) {
                blink.animateTo(0.06f, tween(80))
                blink.animateTo(1f, tween(150))
            }
        }
    }
    LaunchedEffect(state, state.isPuzzled) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        if (state.isPuzzled) state.readAgain() else state.glanceAround()
    }

    val millis by rememberBeatClock(TURN_MS) {}
    val colors = MaterialTheme.colorScheme
    // As in `ComputerEyes`: the lighter one of both, which the black eyes are readable on.
    val color = if (colors.primary.luminance() > 0.35f) colors.primary else colors.inversePrimary
    val path = remember { Path() }
    val browPaths = remember { listOf(LEFT_BROW, RIGHT_BROW).map { PathParser().parsePathString(it).toPath() } }

    Canvas(modifier.onGloballyPositioned { state.bounds = Rect(it.positionInRoot(), it.size.toSize()) }) {
        val unit = size.minDimension
        // Slightly below its middle, so that a finger right on it pushes it down.
        val pushedTo = state.pressPoint - Offset(0f, 0.12f)
        val pushedDegrees = atan2(pushedTo.y, pushedTo.x) * DEGREES
        val away = pushedTo / pushedTo.getDistance().coerceAtLeast(0.01f) * (-0.035f * press.value)
        val bodyLean = look(face.value, 0.6f) * 0.018f + away
        val size = 1f + 0.13f * pop.value

        withTransform({
            scale(size, size)
            translate(bodyLean.x * unit, bodyLean.y * unit)
            rotate(pushedDegrees)
            scale(1f - 0.13f * press.value, 1f + 0.07f * press.value)
            rotate(-pushedDegrees)
        }) {
            val spin = millis % TURN_MS * 360f / TURN_MS
            val dent = 0.09f * press.value * (state.pressPoint.getDistance() * 2f).coerceIn(0f, 1f)
            rotate(spin) {
                body.toPath(path, center, unit, dent, (pushedDegrees - spin) / DEGREES)
                drawPath(path, color)
            }
        }

        // The face lies in front of the body, so it goes further. It is the app's icon: it is moved, never bent.
        val faceLean = look(face.value, 0.6f) * 0.05f + away
        withTransform({
            scale(size, size)
            translate(faceLean.x * unit, faceLean.y * unit - pop.value * 0.03f * unit)
            rotate(tilt.value + look(face.value, 0.6f).x * 3.5f)
            val scale = unit * FACE_WIDTH / Glyph.width
            translate(center.x, center.y)
            scale(scale, scale, Offset.Zero)
            translate(-Glyph.center.x, -Glyph.center.y)
        }) {
            for (eye in 0..1) {
                drawEye(
                    eye = eye,
                    brow = browPaths[eye],
                    pupils = pupils.value,
                    brows = look(brows.value),
                    near = near.value.coerceIn(0f, 1f),
                    lift = if (eye == 0) liftLeft.value else liftRight.value,
                    frown = frown.value,
                    open = (open.value * blink.value).coerceIn(0.05f, 1.1f),
                )
            }
        }
    }
}

private fun DrawScope.drawEye(
    eye: Int,
    brow: Path,
    pupils: Offset,
    brows: Offset,
    near: Float,
    lift: Float,
    frown: Float,
    open: Float,
) {
    val center = EyeCenters[eye]
    val outwards = if (eye == 0) -1f else 1f
    // The brow on the side it looks to goes higher.
    val raised = (brows.x * outwards).coerceAtLeast(0f)
    val lowered = brows.y.coerceAtLeast(0f)
    withTransform({
        translate(brows.x * 24f, brows.y * 55f - raised * 50f - lift)
        rotate(outwards * (raised * 7f - lowered * 5f - frown), Offset(center.x, BROW_HEIGHT))
    }) { drawPath(brow, Ink) }

    drawCircle(Ink, RING_RADIUS, center, style = Stroke(RING_WIDTH))
    // From the middle of the face for what is far away, so that the eyes are parallel; from the eye itself
    // for a finger right in front of it.
    val from = (center - Glyph.center) * (FACE_WIDTH / Glyph.width * near)
    val pupil = center + look(pupils - from, lerp(0.45f, 0.16f, near)) * PUPIL_REACH
    scale(1f, open, pupil) { drawCircle(Ink, PUPIL_RADIUS, pupil) }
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

private const val STEPS = 240
private const val STEP = (2 * PI / STEPS).toFloat()
private const val DEGREES = (180 / PI).toFloat()

/** The shapes have the same mean radius, so that a morph moves its mass around instead of adding some. */
private fun outline(shape: RoundedPolygon): FloatArray {
    val points = shape.cubics.flatMap { cubic ->
        (0 until 24).map {
            val t = it / 24f
            val s = 1 - t
            val x = s * s * s * cubic.anchor0X + 3 * s * s * t * cubic.control0X +
                3 * s * t * t * cubic.control1X + t * t * t * cubic.anchor1X - shape.centerX
            val y = s * s * s * cubic.anchor0Y + 3 * s * s * t * cubic.control0Y +
                3 * s * t * t * cubic.control1Y + t * t * t * cubic.anchor1Y - shape.centerY
            atan2(y, x).let { angle -> if (angle < 0) angle + (2 * PI).toFloat() else angle } to hypot(x, y)
        }
    }.sortedBy { it.first }
    val radii = FloatArray(STEPS) { index ->
        val angle = index * STEP
        val after = points.indexOfFirst { it.first >= angle }.let { if (it < 0) 0 else it }
        val (nextAngle, nextRadius) = points[after]
        val (lastAngle, lastRadius) = points[(after + points.size - 1) % points.size]
        val turn = (2 * PI).toFloat()
        val gap = (nextAngle - lastAngle + turn) % turn
        val part = if (gap < 1e-5f) 0f else ((angle - lastAngle + turn) % turn / gap).coerceIn(0f, 1f)
        lerp(lastRadius, nextRadius, part)
    }
    val mean = radii.average().toFloat()
    return FloatArray(STEPS) { radii[it] / mean * MEAN_RADIUS }
}

/** Nearly round, for the time in which nothing happens. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val CalmShapes = listOf(MaterialShapes.Cookie9Sided, MaterialShapes.Cookie12Sided, MaterialShapes.Cookie7Sided)

/** Each clearly another one than the last, and still round enough for the eyes to stay inside. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val PokedShapes = listOf(MaterialShapes.Cookie6Sided, MaterialShapes.Sunny, MaterialShapes.Pentagon)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val HappyShapes = listOf(MaterialShapes.Sunny)

private val Ink = Color(0xFF0E0E10)

private const val TURN_MS = 40_000L
private const val MEAN_RADIUS = 0.46f

// From here on as in `ComputerEyes`: the glyph of `icons/menubar.svg`, in its units.
private const val FACE_WIDTH = 0.68f
private val Glyph = Rect(80f, 230f, 1720f, 1570f)
private val EyeCenters = listOf(Offset(500f, 1150f), Offset(1300f, 1150f))
private const val RING_RADIUS = 330f
private const val RING_WIDTH = 150f
private const val PUPIL_RADIUS = 120f
private const val PUPIL_REACH = 112f
private const val BROW_HEIGHT = 450f
private const val LEFT_BROW =
    "M208.64 672.27C179.77 693.61 139.07 687.50 117.73 658.64" +
        "C96.39 629.77 102.50 589.07 131.36 567.73C214.05 490.77 278.29 358.65 379.43 336.85" +
        "C480.56 315.06 618.59 403.59 738.16 436.96C784.02 447.00 813.07 492.30 803.04 538.16" +
        "C793.00 584.02 747.70 613.07 701.84 603.04C608.08 589.74 502.77 551.61 420.57 563.15" +
        "C338.37 574.68 279.28 635.90 208.64 672.27Z"
private const val RIGHT_BROW =
    "M1668.64 507.73C1697.50 529.07 1703.61 569.77 1682.27 598.64" +
        "C1660.93 627.50 1620.23 633.61 1591.36 612.27C1520.72 575.90 1461.63 514.68 1379.43 503.15" +
        "C1297.23 491.61 1191.92 529.74 1098.16 543.04C1052.30 553.07 1007.00 524.02 996.96 478.16" +
        "C986.93 432.30 1015.98 387.00 1061.84 376.96C1181.41 343.59 1319.44 255.06 1420.57 276.85" +
        "C1521.71 298.65 1585.95 430.77 1668.64 507.73Z"
