package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.TargetBasedAnimation
import androidx.compose.animation.core.VectorConverter
import androidx.compose.animation.core.animateOffsetAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.Dp
import androidx.graphics.shapes.Morph
import kotlin.random.Random
import kotlinx.coroutines.delay

/**
 * The eyes of the app's icon on one of Material's shapes, which slowly turns into the next one. They look
 * towards [look], whose length is 1 at most.
 */
@Composable
internal fun ComputerEyes(
    look: Offset,
    size: Dp,
    modifier: Modifier = Modifier,
) {
    Box(modifier.size(size), Alignment.Center) {
        SlowShape(
            color = MaterialTheme.colorScheme.computerBody,
            modifier = Modifier.fillMaxSize(),
        )
        Eyes(
            look = look,
            modifier = Modifier.size(
                width = size * EYES_WIDTH,
                height = size * EYES_WIDTH * (Glyph.height / Glyph.width),
            ),
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SlowShape(color: Color, modifier: Modifier) {
    val millis by rememberBeatClock(SHAPE_MS) {}
    val morphs = remember {
        // All of them are round enough for the eyes to stay inside.
        val shapes = listOf(
            MaterialShapes.Cookie9Sided,
            MaterialShapes.Sunny,
            MaterialShapes.Cookie6Sided,
            MaterialShapes.Cookie12Sided,
            MaterialShapes.Cookie7Sided,
        )
        shapes.indices.map { Morph(shapes[it], shapes[(it + 1) % shapes.size]) }
    }
    val path = remember { Path() }
    Canvas(modifier) {
        val change = Change.getValueFromNanos(millis % SHAPE_MS * 1_000_000)
        morphs[(millis / SHAPE_MS % morphs.size).toInt()].toPath(change, path)
        val middle = path.getBounds().center
        rotate(millis % TURN_MS * 360f / TURN_MS) {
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
private fun Eyes(look: Offset, modifier: Modifier) {
    val pupils by animateOffsetAsState(look, PupilSpring, label = "eyesPupils")
    val brows by animateOffsetAsState(look, BrowSpring, label = "eyesBrows")
    val open = remember { Animatable(1f) }
    LaunchedEffect(open) {
        while (true) {
            delay(Random.nextLong(2_600, 4_800))
            open.animateTo(0.06f, tween(80))
            open.animateTo(1f, tween(150))
        }
    }
    val browPaths = remember { browPaths() }

    Canvas(modifier) {
        withTransform({
            scale(size.width / Glyph.width, size.width / Glyph.width, Offset.Zero)
            translate(-Glyph.left, -Glyph.top)
        }) {
            for (eye in 0..1) drawEye(eye, browPaths[eye], pupils, brows, open.value)
        }
    }
}

/**
 * One eye of the glyph, in its units: the left one is 0. The [pupil] and the [brows] go where it looks, by 1
 * at most. The expression comes from the brow, which goes up by [lift] and turns its inner end down by [frown]
 * degrees, and from how far the eye is [open]. Below 1, the [lid] also closes over what is around the pupil,
 * until nothing is left of the eye.
 */
internal fun DrawScope.drawEye(
    eye: Int,
    brow: Path,
    pupil: Offset,
    brows: Offset,
    open: Float,
    lift: Float = 0f,
    frown: Float = 0f,
    lid: Float = 1f,
) {
    if (lid <= 0f) return
    val center = EyeCenters[eye]
    val outwards = if (eye == 0) -1f else 1f
    // The brow on the side it looks to goes higher.
    val raised = (brows.x * outwards).coerceAtLeast(0f)
    val lowered = brows.y.coerceAtLeast(0f)
    // The brow lies on the closed eye and is pushed up by it.
    val closed = (1f - lid).coerceIn(0f, 1f)
    val shown = (lid * 6f).coerceIn(0f, 1f)
    withTransform({
        translate(brows.x * 24f, brows.y * 55f - raised * 50f - lift + closed * (center.y - BROW_HEIGHT))
        rotate(outwards * (raised * 7f - lowered * 5f - frown), Offset(center.x, BROW_HEIGHT))
    }) { drawPath(brow, Ink, alpha = shown) }

    scale(1f, lid.coerceIn(0.02f, 1.15f), center) {
        drawCircle(Ink, RING_RADIUS, center, alpha = shown, style = Stroke(RING_WIDTH))
        val at = center + pupil * PUPIL_REACH
        scale(1f, open, at) { drawCircle(Ink, PUPIL_RADIUS, at, alpha = shown) }
    }
}

/** The brows of both eyes, for [drawEye]. */
internal fun browPaths(): List<Path> = listOf(LEFT_BROW, RIGHT_BROW).map { PathParser().parsePathString(it).toPath() }

/**
 * What Computer is made of: the light one of the two tones in both modes, which the black eyes are readable
 * on. Not `primaryFixedDim`, which falls back to AOSP's default blue on Samsung One UI.
 */
internal val ColorScheme.computerBody: Color
    get() = if (primary.luminance() > 0.35f) primary else inversePrimary

internal val PupilSpring = spring<Offset>(dampingRatio = 0.6f, stiffness = 300f)

/** A little late and with more of a swing, as if the look pulled them along. */
internal val BrowSpring = spring<Offset>(dampingRatio = 0.42f, stiffness = 170f)

private val Ink = Color(0xFF0E0E10)

private const val SHAPE_MS = 1_800L
private const val TURN_MS = 18_000L

/** From one shape to the next, a little beyond it and back. */
private val Change = TargetBasedAnimation(
    animationSpec = spring(dampingRatio = 0.6f, stiffness = 120f, visibilityThreshold = 0.001f),
    typeConverter = Float.VectorConverter,
    initialValue = 0f,
    targetValue = 1f,
)

/** Of the shape's width. */
internal const val EYES_WIDTH = 0.68f

// The glyph of `icons/menubar.svg`, in its units. Only the pupils and the brows move in it.
internal val Glyph = Rect(80f, 230f, 1720f, 1570f)
internal val EyeCenters = listOf(Offset(500f, 1150f), Offset(1300f, 1150f))
private const val RING_RADIUS = 330f
private const val RING_WIDTH = 150f
private const val PUPIL_RADIUS = 120f

/** Until the pupil nearly touches the ring. */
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
