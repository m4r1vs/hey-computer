package io.github.m4r1vs.heycomputer.wear.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearOutSlowInEasing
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
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.graphics.withSave
import androidx.graphics.shapes.CornerRounding
import androidx.graphics.shapes.Morph
import androidx.graphics.shapes.RoundedPolygon
import androidx.graphics.shapes.pill
import androidx.graphics.shapes.star
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.MaterialTheme
import io.github.m4r1vs.heycomputer.ui.components.FaceLook
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.WaveBar
import io.github.m4r1vs.heycomputer.ui.components.WaveDrawing
import io.github.m4r1vs.heycomputer.wear.ui.theme.needsYou
import io.github.m4r1vs.heycomputer.wear.ui.theme.onNeedsYou
import kotlin.random.Random
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Pure `androidx.graphics.shapes` silhouettes normalized to `[0, 1]` matching the Material 3
 * Expressive shape library used by `:app`, keeping phone `compose-material3` out of the `:wear` APK.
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
 * The face of Computer: the eyes of `icons/menubar.svg` on a shape that turns for a while and then stands. Pass
 * `look = null` to let it look around. Unless it [isAwake], it holds still, for when nothing of it can be seen.
 */
@Composable
internal fun WearComputerEyes(
    size: Dp,
    modifier: Modifier = Modifier,
    look: Offset? = null,
    mood: Mood = Mood.CALM,
    isAwake: Boolean = true,
) {
    var idleGaze by remember { mutableStateOf(Offset(0f, 0.25f)) }
    LaunchedEffect(look == null) {
        if (look != null) return@LaunchedEffect
        // Then it stands still but for a blink, as on the phone: each glance is a second of pictures.
        withTimeoutOrNull(FaceLook.shared.life.restAfterMs) {
            while (true) {
                delay(Random.nextLong(2_000, 4_200))
                idleGaze = IDLE_GAZES[Random.nextInt(IDLE_GAZES.size)]
            }
        }
    }
    val effectiveLook = look ?: idleGaze

    Box(modifier.size(size), contentAlignment = Alignment.Center) {
        SlowMascotShape(MaterialTheme.colorScheme.primaryContainer, isAwake, Modifier.fillMaxSize())
        MascotEyes(look = effectiveLook, mood = mood, isAwake = isAwake, modifier = Modifier.size(size * Glyph.part))
    }
}

@Composable
private fun SlowMascotShape(color: Color, isAwake: Boolean, modifier: Modifier) {
    // Nothing is drawn any more once it stands.
    val time = remember { Animatable(0f) }
    LaunchedEffect(time) { time.animateTo(MASCOT_TURNS_MS, tween(MASCOT_TURNS_MS.toInt(), easing = LinearOutSlowInEasing)) }
    LaunchedEffect(time, isAwake) { if (!isAwake) time.snapTo(MASCOT_TURNS_MS) }
    val morphs = remember {
        val shapes = WearShapes.MascotCycle
        shapes.indices.map { Morph(shapes[it], shapes[(it + 1) % shapes.size]) }
    }
    val path = remember { Path() }
    Canvas(modifier) {
        val millis = time.value.toLong()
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
private fun MascotEyes(look: Offset, mood: Mood, isAwake: Boolean, modifier: Modifier) {
    val pupils by animateOffsetAsState(
        targetValue = look,
        animationSpec = springOf(FaceLook.shared.springs.pupils),
        label = "wearEyesPupils",
    )
    val brows by animateOffsetAsState(
        targetValue = look,
        animationSpec = springOf(FaceLook.shared.springs.brows),
        label = "wearEyesBrows",
    )
    val liftLeft by springTo(mood.look.lifts[0])
    val liftRight by springTo(mood.look.lifts[1])
    val frown by springTo(mood.look.frown)
    val lids by springTo(mood.look.open)
    val open = remember { Animatable(1f) }
    val life = FaceLook.shared.life
    LaunchedEffect(open, isAwake) {
        // It may have been about to blink.
        open.snapTo(1f)
        if (!isAwake || currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
        while (true) {
            delay(Random.nextLong(life.blinkEveryMs[0], life.blinkEveryMs[1]))
            open.animateTo(0.06f, tween(life.blinkCloseMs))
            open.animateTo(1f, tween(life.blinkOpenMs))
        }
    }
    val browPaths = remember {
        listOf(Glyph.leftBrow, Glyph.rightBrow).map { PathParser().parsePathString(it).toPath() }
    }

    val ink = MaterialTheme.colorScheme.onPrimaryContainer
    Canvas(modifier) {
        withTransform({
            scale(size.width / Glyph.width, size.width / Glyph.width, Offset.Zero)
            translate(Glyph.width / 2 - Glyph.middle[0], Glyph.width / 2 - Glyph.middle[1])
        }) {
            for (eye in 0..1) {
                val center = Offset(Glyph.eyes[eye][0], Glyph.eyes[eye][1])
                val outwards = if (eye == 0) -1f else 1f
                val raised = (brows.x * outwards).coerceAtLeast(0f)
                val lowered = brows.y.coerceAtLeast(0f)
                withTransform({
                    translate(brows.x * 24f, brows.y * 55f - raised * 50f - if (eye == 0) liftLeft else liftRight)
                    rotate(outwards * (raised * 7f - lowered * 5f - frown), Offset(center.x, Glyph.browHeight))
                }) { drawPath(browPaths[eye], ink) }

                drawCircle(ink, Glyph.ringRadius, center, style = Stroke(Glyph.ringWidth))
                val pupil = center + pupils * Glyph.pupilReach
                scale(1f, (open.value * lids).coerceAtLeast(0.05f), pupil) { drawCircle(ink, Glyph.pupilRadius, pupil) }
            }
        }
    }
}

@Composable
private fun springTo(target: Float) = animateFloatAsState(target, springOf(FaceLook.shared.springs.mood), label = "wearEyesMood")

private fun <T> springOf(look: FaceLook.Spring) = spring<T>(look.damping.toFloat(), look.stiffness.toFloat())

/** The mark of a question on every device: a question mark on a shape with nine sides, which stands still. */
@Composable
internal fun WearQuestionMark(size: Dp, modifier: Modifier = Modifier) {
    val color = needsYou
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
            tint = onNeedsYou,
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
 * The wave at work and the face that dives into it, as in the composer of the phone but smaller. Each new [step] throws a
 * swell to both sides, and once there [hasAnswer] is something to read the face comes out.
 */
@Composable
internal fun WearWave(
    step: Any?,
    hasAnswer: Boolean,
    onBeat: () -> Unit,
    onStepJump: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val bar = remember { WaveBar() }
    val drawing = remember { WaveDrawing(bar) }
    var picture by remember { mutableIntStateOf(0) }
    var mood by remember { mutableStateOf(bar.mood) }
    var gaze by remember { mutableStateOf(bar.gaze) }
    var isFaceSeen by remember { mutableStateOf(bar.isFaceSeen) }
    LaunchedEffect(bar, step, hasAnswer) {
        val motion = currentCoroutineContext()[MotionDurationScale]
        bar.reduce(motion?.scaleFactor == 0f)
        val isStep = bar.state == WaveBar.State.THINKING && !hasAnswer
        bar.become(if (hasAnswer) WaveBar.State.ANSWER else WaveBar.State.THINKING)
        if (isStep) {
            bar.step()
            if (motion?.scaleFactor != 0f) onStepJump()
        }
        var last = withFrameNanos { it }
        var beats = bar.beats
        // Until nothing moves any more.
        while (true) {
            mood = bar.mood
            gaze = bar.gaze
            isFaceSeen = bar.isFaceSeen
            picture++
            val wait = bar.nextIn() ?: break
            delay((wait * 1000).toLong())
            withFrameNanos { now ->
                bar.advance((now - last) / 1e9)
                last = now
            }
            if (bar.beats != beats && !hasAnswer) onBeat()
            beats = bar.beats
        }
    }

    val density = LocalDensity.current.density
    val colors = MaterialTheme.colorScheme
    val tones = remember(colors) {
        WaveDrawing.Tones(colors.surfaceContainerHigh.toArgb(), colors.surfaceContainer.toArgb(), colors.primaryContainer.toArgb())
    }
    // All of it is the one of the phone, seen from further away.
    fun DrawScope.onBar(draw: android.graphics.Canvas.() -> Unit) = drawIntoCanvas { canvas ->
        picture
        val scale = density * WATCH_SCALE
        canvas.nativeCanvas.withSave {
            scale(scale, scale)
            draw()
        }
    }
    Box(
        modifier
            .fillMaxWidth()
            .height(WAVE_HEIGHT)
            .progressSemantics()
            .onSizeChanged {
                bar.place((it.width / density / WATCH_SCALE).toDouble(), (it.height / density / WATCH_SCALE).toDouble())
                picture++
            }
            .drawBehind { onBar { drawing.draw(this, tones) } },
    ) {
        WearComputerEyes(
            size = WATCH_FACE,
            look = Offset(gaze.x, gaze.y).takeIf { it != Offset.Zero },
            mood = mood,
            isAwake = isFaceSeen,
            modifier = Modifier
                .drawWithContent {
                    if (!isFaceSeen) return@drawWithContent
                    onBar {
                        drawing.clipFace(this)
                        scale(1 / (density * WATCH_SCALE), 1 / (density * WATCH_SCALE))
                        this@drawWithContent.drawContent()
                    }
                }
                .graphicsLayer {
                    if (!isFaceSeen) return@graphicsLayer
                    picture
                    translationX = bar.x.toFloat() * WATCH_SCALE * density - size.width / 2
                    translationY = bar.y.toFloat() * WATCH_SCALE * density - size.height / 2
                    rotationZ = bar.angle.toFloat()
                    scaleX = bar.scaleX.toFloat()
                    scaleY = bar.scaleY.toFloat()
                },
        )
    }
}

/** Of what it is in the composer of the phone. */
private const val WATCH_SCALE = 0.65f
private val WATCH_FACE = 52.dp * WATCH_SCALE
private val WAVE_HEIGHT = 42.dp

private const val MASCOT_SHAPE_MS = 1_800L
private const val MASCOT_TURN_MS = 18_000L

/** For so long it changes its shape: whole ones. */
private const val MASCOT_TURNS_MS = 4 * 1_800f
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

private val Glyph = FaceLook.shared.glyph
