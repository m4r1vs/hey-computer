package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.progressSemantics
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.unit.dp
import androidx.graphics.shapes.Morph
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.sin
import kotlinx.coroutines.currentCoroutineContext

/**
 * Shows that a turn is running: a shape rolls to and fro on a wave, which is highest around it, and
 * keeps changing into other shapes. It jumps at each new [step].
 *
 * Both can be felt while it [isThinking], and not while there is an answer to read or to give.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun ThinkingWave(
    step: Any?,
    isThinking: Boolean,
    haptics: HapticsPlayer,
    modifier: Modifier = Modifier,
) {
    val millis by rememberBeatClock(SHAPE_MS, START_MS) {
        if (isThinking) haptics.play(HapticCue.THINKING_BEAT)
    }

    val jump = remember { Animatable(0f) }
    LaunchedEffect(step) {
        if (step == null) return@LaunchedEffect
        val isMoving = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        if (isThinking && isMoving) haptics.play(HapticCue.THINKING_STEP)
        jump.animateTo(0f, spring(Spring.DampingRatioHighBouncy, Spring.StiffnessMediumLow), initialVelocity = 9f)
    }

    val morphs = remember { SHAPES.indices.map { Morph(SHAPES[it], SHAPES[(it + 1) % SHAPES.size]) } }
    val shape = remember { Path() }
    val wave = remember { Path() }
    val roller = MaterialTheme.colorScheme.primary
    val crest = MaterialTheme.colorScheme.primary
    val calm = MaterialTheme.colorScheme.secondaryContainer

    Canvas(
        modifier
            .fillMaxWidth()
            .height(44.dp)
            .progressSemantics(),
    ) {
        val time = millis
        val radius = 13.dp.toPx()
        val way = size.width - 2 * radius
        // Slower at the ends, where it turns around.
        val x = radius + way * (1f - cos(PI.toFloat() * time / CROSSING_MS)) / 2f
        val surface = Surface(size.width, size.height * 0.62f, x, time, this)

        val gap = radius + 5.dp.toPx()
        val line = Stroke(width = 5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
        val brush = Brush.horizontalGradient(
            listOf(calm, crest, calm),
            startX = x - size.width * 0.45f,
            endX = x + size.width * 0.45f,
        )
        wave.rewind()
        surface.trace(wave, line.width / 2, x - gap)
        surface.trace(wave, x + gap, size.width - line.width / 2)
        drawPath(wave, brush, style = line)

        val lift = jump.value * 16.dp.toPx()
        val beat = time / SHAPE_MS
        val change = FastOutSlowInEasing.transform(((time % SHAPE_MS) / CHANGE_MS.toFloat()).coerceAtMost(1f))
        morphs[(beat % morphs.size).toInt()].toPath(change, shape)
        translate(x - radius, surface.height(x) - radius - lift) {
            // As far as a wheel turns on that way.
            rotate(Math.toDegrees((x / radius).toDouble()).toFloat(), pivot = Offset(radius, radius)) {
                scale(2 * radius, 2 * radius, pivot = Offset.Zero) { drawPath(shape, roller) }
            }
        }
    }
}

/** The water at one moment: its height at each place, highest around [center]. */
private class Surface(
    private val width: Float,
    private val middle: Float,
    private val center: Float,
    private val time: Long,
    scope: DrawScope,
) {
    private val amplitude = with(scope) { 6.dp.toPx() }
    private val length = with(scope) { 34.dp.toPx() }
    private val reach = with(scope) { 84.dp.toPx() }
    private val point = with(scope) { 3.dp.toPx() }

    fun height(x: Float): Float {
        val near = (x - center) / reach
        // It is calm at both ends, where the line stops.
        val shore = (minOf(x, width - x) / length).coerceIn(0f, 1f)
        val swell = amplitude * shore * (0.18f + 0.82f * exp(-near * near))
        return middle + swell * sin(2 * PI.toFloat() * (x / length - time / WAVE_MS))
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

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val SHAPES = listOf(
    MaterialShapes.Cookie9Sided,
    MaterialShapes.Clover4Leaf,
    MaterialShapes.Sunny,
    MaterialShapes.Pentagon,
    MaterialShapes.SoftBurst,
    MaterialShapes.Flower,
    MaterialShapes.Cookie4Sided,
)

/** Not at the edge, for the one still picture there is without animations. */
private const val START_MS = 900L
private const val CROSSING_MS = 2_600f
private const val WAVE_MS = 900f
private const val SHAPE_MS = 1_100L
private const val CHANGE_MS = 520L
