package io.github.m4r1vs.heycomputer.wear.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.TargetBasedAnimation
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.animateOffsetAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.withInfiniteAnimationFrameMillis
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.progressSemantics
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.QuestionMark
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.LongState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.graphics.shapes.CornerRounding
import androidx.graphics.shapes.Morph
import androidx.graphics.shapes.RoundedPolygon
import androidx.graphics.shapes.pill
import androidx.graphics.shapes.star
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.MaterialTheme
import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import io.github.m4r1vs.heycomputer.wear.ui.theme.needsYou
import io.github.m4r1vs.heycomputer.wear.ui.theme.onNeedsYou
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin
import kotlin.random.Random
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay

/**
 * Pure `androidx.graphics.shapes` silhouettes normalized to `[0, 1]` matching the Material 3
 * Expressive shape library used by `:app` (`ComputerEyes`, `ThinkingWave`, `ListeningShape`),
 * keeping phone `compose-material3` out of the `:wear` APK.
 */
internal object WearShapes {
    val Cookie4: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 4,
        innerRadius = 0.78f,
        rounding = CornerRounding(0.32f),
        innerRounding = CornerRounding(0.32f),
    ).normalized()

    val Cookie6: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 6,
        innerRadius = 0.84f,
        rounding = CornerRounding(0.28f),
        innerRounding = CornerRounding(0.28f),
    ).normalized()

    val Cookie7: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 7,
        innerRadius = 0.86f,
        rounding = CornerRounding(0.26f),
        innerRounding = CornerRounding(0.26f),
    ).normalized()

    val Cookie9: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 9,
        innerRadius = 0.88f,
        rounding = CornerRounding(0.24f),
        innerRounding = CornerRounding(0.24f),
    ).normalized()

    val Cookie12: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 12,
        innerRadius = 0.90f,
        rounding = CornerRounding(0.20f),
        innerRounding = CornerRounding(0.20f),
    ).normalized()

    val Sunny: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 8,
        innerRadius = 0.80f,
        rounding = CornerRounding(0.18f),
        innerRounding = CornerRounding(0.18f),
    ).normalized()

    val Clover4: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 4,
        innerRadius = 0.45f,
        rounding = CornerRounding(0.36f),
        innerRounding = CornerRounding(0.14f),
    ).normalized()

    val Pentagon: RoundedPolygon = RoundedPolygon(
        numVertices = 5,
        rounding = CornerRounding(0.30f),
    ).normalized()

    val SoftBurst: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 10,
        innerRadius = 0.74f,
        rounding = CornerRounding(0.22f),
        innerRounding = CornerRounding(0.22f),
    ).normalized()

    val Flower: RoundedPolygon = RoundedPolygon.star(
        numVerticesPerRadius = 8,
        innerRadius = 0.66f,
        rounding = CornerRounding(0.34f),
        innerRounding = CornerRounding(0.12f),
    ).normalized()

    val Pill: RoundedPolygon = RoundedPolygon.pill(
        width = 1.25f,
        height = 0.85f,
    ).normalized()

    val MascotCycle: List<RoundedPolygon> = listOf(Cookie9, Sunny, Cookie6, Cookie12, Cookie7)
    val LoaderCycle: List<RoundedPolygon> = listOf(SoftBurst, Cookie9, Pentagon, Pill, Sunny, Cookie4, Flower)
    val WaveCycle: List<RoundedPolygon> = listOf(Cookie9, Clover4, Sunny, Pentagon, SoftBurst, Flower, Cookie4)
}

internal fun Morph.writeToComposePath(progress: Float, out: Path) {
    out.rewind()
    var first = true
    forEachCubic(progress) { cubic ->
        if (first) {
            out.moveTo(cubic.anchor0X, cubic.anchor0Y)
            first = false
        }
        out.cubicTo(
            cubic.control0X,
            cubic.control0Y,
            cubic.control1X,
            cubic.control1Y,
            cubic.anchor1X,
            cubic.anchor1Y,
        )
    }
    out.close()
}

@Composable
internal fun rememberWearBeatClock(beatMs: Long, startMs: Long = 0L, onBeat: () -> Unit = {}): LongState {
    val clock = remember { mutableLongStateOf(startMs) }
    val beat by rememberUpdatedState(onBeat)
    LaunchedEffect(clock, beatMs) {
        if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        val start = withInfiniteAnimationFrameMillis { it } - clock.longValue
        while (true) {
            withInfiniteAnimationFrameMillis {
                val now = it - start
                val isNext = now / beatMs == clock.longValue / beatMs + 1
                clock.longValue = now
                if (isNext) beat()
            }
        }
    }
    return clock
}

/**
 * Hey Computer's signature mascot (`icons/menubar.svg` eyes on a slowly morphing cookie/sunny
 * silhouette), adapted for the round watch face. Pass `look = null` for a calm organic idle gaze.
 */
@Composable
internal fun WearComputerEyes(
    size: Dp,
    modifier: Modifier = Modifier,
    look: Offset? = null,
    shapeColor: Color = defaultMascotColor(),
) {
    var idleGaze by remember { mutableStateOf(Offset(0f, 0.25f)) }
    LaunchedEffect(look == null) {
        if (look != null) return@LaunchedEffect
        while (true) {
            delay(Random.nextLong(2_000, 4_200))
            idleGaze = IDLE_GAZES[Random.nextInt(IDLE_GAZES.size)]
        }
    }
    val effectiveLook = look ?: idleGaze

    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        SlowMascotShape(
            color = shapeColor,
            modifier = Modifier.fillMaxSize(),
        )
        MascotEyes(
            look = effectiveLook,
            modifier = Modifier.size(
                width = size * EYES_WIDTH,
                height = size * EYES_WIDTH * (Glyph.height / Glyph.width),
            ),
        )
    }
}

@Composable
private fun defaultMascotColor(): Color {
    val colors = MaterialTheme.colorScheme
    return if (colors.primary.luminance() > 0.30f) colors.primary else colors.onPrimaryContainer
}

@Composable
private fun SlowMascotShape(color: Color, modifier: Modifier) {
    val millis by rememberWearBeatClock(MASCOT_SHAPE_MS)
    val morphs = remember {
        val shapes = WearShapes.MascotCycle
        shapes.indices.map { Morph(shapes[it], shapes[(it + 1) % shapes.size]) }
    }
    val path = remember { Path() }
    Canvas(modifier) {
        val change = MascotChange.getValueFromNanos(millis % MASCOT_SHAPE_MS * 1_000_000)
        morphs[(millis / MASCOT_SHAPE_MS % morphs.size).toInt()].writeToComposePath(change, path)
        val middle = path.getBounds().center
        rotate(millis % MASCOT_TURN_MS * 360f / MASCOT_TURN_MS) {
            translate(center.x, center.y) {
                scale(size.minDimension, pivot = Offset.Zero) {
                    translate(-middle.x, -middle.y) {
                        drawPath(path, color)
                    }
                }
            }
        }
    }
}

@Composable
private fun MascotEyes(look: Offset, modifier: Modifier) {
    val pupils by animateOffsetAsState(
        targetValue = look,
        animationSpec = spring(dampingRatio = 0.6f, stiffness = 300f),
        label = "wearEyesPupils",
    )
    val brows by animateOffsetAsState(
        targetValue = look,
        animationSpec = spring(dampingRatio = 0.42f, stiffness = 170f),
        label = "wearEyesBrows",
    )
    val open = remember { Animatable(1f) }
    LaunchedEffect(open) {
        while (true) {
            delay(Random.nextLong(2_600, 4_800))
            open.animateTo(0.06f, tween(80))
            open.animateTo(1f, tween(150))
        }
    }
    val browPaths = remember {
        listOf(LEFT_BROW, RIGHT_BROW).map { PathParser().parsePathString(it).toPath() }
    }

    Canvas(modifier) {
        withTransform({
            scale(size.width / Glyph.width, size.width / Glyph.width, Offset.Zero)
            translate(-Glyph.left, -Glyph.top)
        }) {
            for (eye in 0..1) {
                val center = EyeCenters[eye]
                val outwards = if (eye == 0) -1f else 1f
                val raised = (brows.x * outwards).coerceAtLeast(0f)
                val lowered = brows.y.coerceAtLeast(0f)
                withTransform({
                    translate(brows.x * 24f, brows.y * 55f - raised * 50f)
                    rotate(outwards * (raised * 7f - lowered * 5f), Offset(center.x, BROW_HEIGHT))
                }) { drawPath(browPaths[eye], MascotInk) }

                drawCircle(MascotInk, RING_RADIUS, center, style = Stroke(RING_WIDTH))
                val pupil = center + pupils * PUPIL_REACH
                scale(1f, open.value, pupil) { drawCircle(MascotInk, PUPIL_RADIUS, pupil) }
            }
        }
    }
}

/** The mark of a question on every device: a question mark on a shape with nine sides, which stands still. */
@Composable
internal fun WearQuestionMark(size: Dp, modifier: Modifier = Modifier) {
    val color = MaterialTheme.colorScheme.needsYou
    val path = remember { Path().also { Morph(WearShapes.Cookie9, WearShapes.Cookie9).writeToComposePath(0f, it) } }
    Box(modifier.size(size), Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val middle = path.getBounds().center
            translate(center.x, center.y) {
                scale(this.size.minDimension, pivot = Offset.Zero) {
                    translate(-middle.x, -middle.y) { drawPath(path, color) }
                }
            }
        }
        Icon(
            Icons.Rounded.QuestionMark,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onNeedsYou,
            modifier = Modifier.size(size * 0.6f),
        )
    }
}

/**
 * M3 Expressive 7-shape morphing loading indicator (replaces baseline indeterminate circular
 * progress indicators for waits under 5 seconds). Supports both uncontained (`primary`) and
 * contained (`onPrimaryContainer` inside a circular `primaryContainer`) modes, plus optional
 * voice-reactive scale for `ListeningScreen`.
 */
@Composable
internal fun WearLoadingIndicator(
    modifier: Modifier = Modifier,
    size: Dp = 44.dp,
    contained: Boolean = false,
    color: Color = if (contained) {
        MaterialTheme.colorScheme.onPrimaryContainer
    } else {
        MaterialTheme.colorScheme.primary
    },
    containerColor: Color = MaterialTheme.colorScheme.primaryContainer,
    voiceScale: Float = 1f,
    onBeat: () -> Unit = {},
) {
    val millis by rememberWearBeatClock(LOADER_BEAT_MS, onBeat = onBeat)
    val morphs = remember {
        val shapes = WearShapes.LoaderCycle
        shapes.indices.map { Morph(shapes[it], shapes[(it + 1) % shapes.size]) }
    }
    val path = remember { Path() }
    val smoothScale by animateFloatAsState(
        targetValue = voiceScale.coerceIn(0.85f, 1.35f),
        animationSpec = MaterialTheme.motionScheme.fastSpatialSpec(),
        label = "wearLoaderScale",
    )

    val boxModifier = if (contained) {
        modifier
            .size(size)
            .clip(CircleShape)
            .background(containerColor)
    } else {
        modifier.size(size)
    }

    Box(modifier = boxModifier.progressSemantics(), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val beat = millis / LOADER_BEAT_MS
            val change = LoaderChange.getValueFromNanos(millis % LOADER_BEAT_MS * 1_000_000)
            morphs[(beat % morphs.size).toInt()].writeToComposePath(change, path)
            val middle = path.getBounds().center
            val turned = (beat % 4 + change) * 90f + millis % LOADER_TURN_MS * 360f / LOADER_TURN_MS
            val extent = (if (contained) 0.64f else 0.74f) * smoothScale
            rotate(turned) {
                translate(center.x, center.y) {
                    scale(this.size.minDimension * extent, pivot = Offset.Zero) {
                        translate(-middle.x, -middle.y) { drawPath(path, color) }
                    }
                }
            }
        }
    }
}

/**
 * Shared Hey Computer thinking wave (`assets/turn.json` via `TurnLook.shared.wave`), scaled for
 * the round watch canvas: a 7-shape roller glides across a sine wave and springs upward on each
 * new agent [step].
 */
@Composable
internal fun WearThinkingWave(
    step: Any?,
    isThinking: Boolean,
    onBeat: () -> Unit,
    onStepJump: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val look = TurnLook.shared.wave
    val millis by rememberWearBeatClock(look.shapeMs, look.startMs) {
        if (isThinking) onBeat()
    }

    val jump = remember { Animatable(0f) }
    LaunchedEffect(step) {
        if (step == null) return@LaunchedEffect
        val isMoving = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        if (isThinking && isMoving) onStepJump()
        jump.animateTo(
            targetValue = 0f,
            animationSpec = spring(look.jump.damping, look.jump.stiffness),
            initialVelocity = look.jump.velocity,
        )
    }

    val morphs = remember {
        val shapes = WearShapes.WaveCycle
        shapes.indices.map { Morph(shapes[it], shapes[(it + 1) % shapes.size]) }
    }
    val shape = remember { Path() }
    val wave = remember { Path() }
    val roller = MaterialTheme.colorScheme.primary
    val crest = MaterialTheme.colorScheme.primary
    val calm = MaterialTheme.colorScheme.secondaryContainer

    Canvas(
        modifier
            .fillMaxWidth()
            .height((look.height * WATCH_WAVE_SCALE).dp)
            .progressSemantics(),
    ) {
        val time = millis
        val radius = (look.radius * WATCH_WAVE_SCALE).dp.toPx()
        val way = (size.width - 2 * radius).coerceAtLeast(1f)
        val x = radius + way * (1f - cos(PI.toFloat() * time / look.crossingMs)) / 2f
        val surface = WaveSurface(size.width, size.height * look.middle, x, time, look, this)

        val gap = radius + (look.gap * WATCH_WAVE_SCALE).dp.toPx()
        val line = Stroke(
            width = (look.line * WATCH_WAVE_SCALE).dp.toPx(),
            cap = StrokeCap.Round,
            join = StrokeJoin.Round,
        )
        val brush = Brush.horizontalGradient(
            listOf(calm, crest, calm),
            startX = x - size.width * look.fade,
            endX = x + size.width * look.fade,
        )
        wave.rewind()
        surface.trace(wave, line.width / 2, x - gap)
        surface.trace(wave, x + gap, size.width - line.width / 2)
        drawPath(wave, brush, style = line)

        val lift = jump.value * (look.jump.height * WATCH_WAVE_SCALE).dp.toPx()
        val beat = time / look.shapeMs
        val change = FastOutSlowInEasing.transform(
            ((time % look.shapeMs) / look.changeMs.toFloat()).coerceAtMost(1f),
        )
        morphs[(beat % morphs.size).toInt()].writeToComposePath(change, shape)
        val middle = shape.getBounds().center
        translate(x, surface.height(x) - lift) {
            rotate(Math.toDegrees((x / radius).toDouble()).toFloat(), pivot = Offset.Zero) {
                scale(2 * radius, 2 * radius, pivot = Offset.Zero) {
                    translate(-middle.x, -middle.y) {
                        drawPath(shape, roller)
                    }
                }
            }
        }
    }
}

private class WaveSurface(
    private val width: Float,
    private val middle: Float,
    private val center: Float,
    private val time: Long,
    private val look: TurnLook.Wave,
    scope: DrawScope,
) {
    private val amplitude = with(scope) { (look.amplitude * WATCH_WAVE_SCALE).dp.toPx() }
    private val length = with(scope) { (look.length * WATCH_WAVE_SCALE).dp.toPx() }
    private val reach = with(scope) { (look.reach * WATCH_WAVE_SCALE).dp.toPx() }
    private val point = with(scope) { 3.dp.toPx() }

    fun height(x: Float): Float {
        val near = (x - center) / reach
        val shore = (minOf(x, width - x) / length).coerceIn(0f, 1f)
        val swell = amplitude * shore * (look.calm + (1f - look.calm) * exp(-near * near))
        return middle + swell * sin(2 * PI.toFloat() * (x / length - time / look.waveMs))
    }

    fun trace(path: Path, from: Float, to: Float) {
        if (to <= from) return
        path.moveTo(from, height(from))
        var x = from
        while (to - x > point) {
            x += point
            path.lineTo(x, height(x))
        }
        path.lineTo(to, height(to))
    }
}

private const val WATCH_WAVE_SCALE = 0.85f

private val MascotInk = Color(0xFF0E0E10)
private const val MASCOT_SHAPE_MS = 1_800L
private const val MASCOT_TURN_MS = 18_000L
private val MascotChange = TargetBasedAnimation(
    animationSpec = spring(dampingRatio = 0.6f, stiffness = 120f, visibilityThreshold = 0.001f),
    typeConverter = Float.VectorConverter,
    initialValue = 0f,
    targetValue = 1f,
)
private val IDLE_GAZES = listOf(
    Offset(0f, 0.28f),
    Offset(-0.42f, 0.20f),
    Offset(0.45f, 0.15f),
    Offset(0.25f, -0.35f),
    Offset(0f, 0.45f),
)

private const val LOADER_BEAT_MS = 650L
private const val LOADER_TURN_MS = 4_666L
private val LoaderChange = TargetBasedAnimation(
    animationSpec = spring(dampingRatio = 0.6f, stiffness = 200f, visibilityThreshold = 0.1f),
    typeConverter = Float.VectorConverter,
    initialValue = 0f,
    targetValue = 1f,
)

private const val EYES_WIDTH = 0.68f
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
