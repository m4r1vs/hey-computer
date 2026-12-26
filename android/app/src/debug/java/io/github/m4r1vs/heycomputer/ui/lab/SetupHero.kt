package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Smartphone
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.graphics.shapes.Morph
import kotlin.math.floor

internal val SETUP_BAR_HEIGHT = 64.dp

/** Below the app bar: the shape, the headline and one line. */
internal val SETUP_HERO_HEIGHT = 280.dp

/**
 * "Is my phone ready?" as one shape and one headline. [collapse] is 0 for the hero and 1 for its place in
 * the app bar. It is read while placing and drawing only, so that scrolling recomposes nothing.
 */
@Composable
internal fun SetupHero(
    openChecks: Int,
    isPaired: Boolean,
    supporting: String,
    collapse: () -> Float,
    topInset: Dp,
    modifier: Modifier = Modifier,
) {
    val appear = fadeIn(motion.defaultEffectsSpec())
    val vanish = fadeOut(motion.fastEffectsSpec())
    Layout(
        content = {
            ReadinessShape(openChecks, isPaired, roll = collapse, Modifier.size(SHAPE_SIZE))
            RollingCount(
                count = openChecks.takeIf { isPaired && it > 0 },
                words = when {
                    !isPaired -> "Pair this phone"
                    openChecks == 0 -> "All set"
                    openChecks == 1 -> " thing left"
                    else -> " things left"
                },
                style = LabType.headline,
                isAnnounced = true,
            )
            AnimatedContent(
                targetState = supporting,
                transitionSpec = { (appear togetherWith vanish).using(SizeTransform(clip = false)) },
                contentAlignment = Alignment.TopCenter,
                label = "supporting",
            ) {
                Text(
                    text = it,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
        },
        modifier = modifier,
    ) { measurables, constraints ->
        val loose = Constraints(maxWidth = constraints.maxWidth - 64.dp.roundToPx())
        val (shape, headline, line) = measurables.map { it.measure(loose) }
        val width = constraints.maxWidth
        val inset = topInset.toPx()
        val bar = SETUP_BAR_HEIGHT.toPx()
        layout(width, (inset + bar + SETUP_HERO_HEIGHT.toPx()).toInt()) {
            val top = inset + bar
            shape.placeWithLayer(0, 0) {
                val p = collapse()
                // Shrinks ahead of its way up, so that it never runs into the headline beside it.
                val small = 1f - (1f - p) * (1f - p)
                val size = lerp(1f, BAR_SHAPE_SIZE / SHAPE_SIZE, small)
                transformOrigin = TransformOrigin(0f, 0f)
                scaleX = size
                scaleY = size
                translationX = lerp((width - shape.width) / 2f, BAR_SHAPE_START.toPx(), p)
                translationY = lerp(top, inset + (bar - BAR_SHAPE_SIZE.toPx()) / 2f, p)
            }
            headline.placeWithLayer(0, 0) {
                val p = collapse()
                val aside = 1f - (1f - p) * (1f - p)
                translationX = lerp((width - headline.width) / 2f, BAR_HEADLINE_START.toPx(), aside)
                translationY = lerp(
                    top + shape.height + 20.dp.toPx(),
                    inset + (bar - headline.height) / 2f,
                    p,
                )
            }
            line.placeWithLayer(0, 0) {
                val p = collapse()
                alpha = (1f - p * 3f).coerceIn(0f, 1f)
                translationX = (width - line.width) / 2f
                translationY = lerp(top + shape.height + 20.dp.toPx() + headline.height + 6.dp.toPx(), top, p)
            }
        }
    }
}

/**
 * The more is open, the more points. The number of open checks is one animated position along [STEPS], so
 * two checks that pass in quick succession are one longer movement and never a jump.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ReadinessShape(openChecks: Int, isPaired: Boolean, roll: () -> Float, modifier: Modifier) {
    val step = if (isPaired) openChecks.coerceAtMost(STEPS.lastIndex - 1) else STEPS.lastIndex
    val isReady = isPaired && openChecks == 0
    val position = remember { Animatable(step.toFloat()) }
    val swell = remember { Animatable(1f) }
    val turn = motion.slowSpatialSpec<Float>()
    val settle = motion.fastSpatialSpec<Float>()
    LaunchedEffect(step) {
        if (position.targetValue != step.toFloat()) position.animateTo(step.toFloat(), turn)
    }
    LaunchedEffect(step) {
        // A push rather than a second target: it takes a check in, and the spring brings it back.
        if (position.value != step.toFloat()) swell.animateTo(1f, settle, initialVelocity = SWELL_PUSH)
    }
    val check = animateFloatAsState(if (isReady) 1f else 0f, motion.slowEffectsSpec(), label = "check")

    val container = MaterialTheme.colorScheme.primary
    val content = MaterialTheme.colorScheme.onPrimary
    val morphs = remember { STEPS.zipWithNext { rounder, spikier -> Morph(rounder, spikier) } }
    val path = remember { Path() }
    Box(
        modifier.clearAndSetSemantics { },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.fillMaxSize()) {
            // The spring runs past both ends; the shapes end there.
            val at = position.value.coerceIn(0f, morphs.size.toFloat())
            val index = floor(at).toInt().coerceAtMost(morphs.lastIndex)
            morphs[index].toPath(at - index, path)
            val middle = path.getBounds().center
            rotate(position.value * STEP_TURN - roll() * ROLL_TURN) {
                translate(center.x, center.y) {
                    scale(size.minDimension * swell.value, pivot = Offset.Zero) {
                        translate(-middle.x, -middle.y) { drawPath(path, container) }
                    }
                }
            }
        }
        Icon(
            imageVector = Icons.Rounded.Smartphone,
            contentDescription = null,
            tint = content,
            modifier = Modifier
                .size(SHAPE_SIZE * 0.36f)
                .graphicsLayer {
                    alpha = (1f - check.value * 2f).coerceIn(0f, 1f)
                    val size = 1f - 0.4f * check.value
                    scaleX = size
                    scaleY = size
                },
        )
        DrawnCheck({ check.value }, content, Modifier.size(SHAPE_SIZE * 0.44f))
    }
}

/** A check mark that is written from left to right. */
@Composable
private fun DrawnCheck(progress: () -> Float, color: Color, modifier: Modifier) {
    val whole = remember { Path() }
    val part = remember { Path() }
    val measure = remember { PathMeasure() }
    Canvas(modifier) {
        // The second half of the change; the first one is the phone leaving.
        val drawn = ((progress() - 0.35f) / 0.65f).coerceIn(0f, 1f)
        if (drawn == 0f) return@Canvas
        whole.rewind()
        whole.moveTo(size.width * 0.14f, size.height * 0.54f)
        whole.lineTo(size.width * 0.40f, size.height * 0.79f)
        whole.lineTo(size.width * 0.87f, size.height * 0.25f)
        measure.setPath(whole, false)
        part.rewind()
        measure.getSegment(0f, measure.length * drawn, part, true)
        drawPath(
            part,
            color,
            style = Stroke(size.width * 0.12f, cap = StrokeCap.Round, join = StrokeJoin.Round),
        )
    }
}

/** [words] with a number before them that rolls down when it falls and up when it grows. */
@Composable
internal fun RollingCount(count: Int?, words: String, style: TextStyle, isAnnounced: Boolean = false) {
    val spatial = motion.defaultSpatialSpec<IntOffset>()
    val size = motion.defaultSpatialSpec<IntSize>()
    val appear = fadeIn(motion.defaultEffectsSpec())
    val vanish = fadeOut(motion.fastEffectsSpec())
    Row(
        Modifier.clearAndSetSemantics {
            contentDescription = "${count ?: ""}$words"
            if (isAnnounced) {
                heading()
                liveRegion = LiveRegionMode.Polite
            }
        },
    ) {
        AnimatedContent(
            targetState = count,
            transitionSpec = {
                val way = if ((targetState ?: 0) < (initialState ?: 0)) 1 else -1
                val enter = slideInVertically(spatial) { -it * way * 3 / 4 } + appear
                val exit = slideOutVertically(spatial) { it * way * 3 / 4 } + vanish
                (enter togetherWith exit).using(SizeTransform(clip = false) { _, _ -> size })
            },
            label = "count",
        ) { Text(it?.toString().orEmpty(), style = style) }
        AnimatedContent(
            targetState = words,
            transitionSpec = {
                // A new headline takes the way of the numbers; one letter less is not worth a movement.
                val isHeadline = !initialState.startsWith(" ") || !targetState.startsWith(" ")
                val enter = if (isHeadline) slideInVertically(spatial) { -it * 3 / 4 } + appear else appear
                val exit = if (isHeadline) slideOutVertically(spatial) { it * 3 / 4 } + vanish else vanish
                (enter togetherWith exit).using(SizeTransform(clip = false) { _, _ -> size })
            },
            label = "words",
        ) { Text(it, style = style, maxLines = 1) }
    }
}

private val SHAPE_SIZE = 184.dp
private val BAR_SHAPE_SIZE = 40.dp

/** After the back button. */
private val BAR_SHAPE_START = 56.dp
private val BAR_HEADLINE_START = 108.dp

/** By the number of open checks; the last one is for a phone that has no server yet. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val STEPS = listOf(
    MaterialShapes.Circle,
    MaterialShapes.Cookie9Sided,
    MaterialShapes.Sunny,
    MaterialShapes.SoftBurst,
    MaterialShapes.Burst,
    MaterialShapes.Boom,
)

/** Degrees per check, so that each one also moves the shape on like a dial. */
private const val STEP_TURN = 40f

/** Degrees that it rolls on its way into the app bar. */
private const val ROLL_TURN = 120f
private const val SWELL_PUSH = 3.2f
