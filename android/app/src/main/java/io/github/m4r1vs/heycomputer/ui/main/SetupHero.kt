package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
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
import androidx.compose.material3.MotionScheme
import androidx.compose.material3.Text
import androidx.compose.material3.contentColorFor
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
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.graphics.shapes.Morph
import io.github.m4r1vs.heycomputer.ui.theme.emphasizedStatement
import io.github.m4r1vs.heycomputer.ui.theme.statement
import kotlin.math.floor

/**
 * The height of [SetupHero] below the app bar. It depends on the size of the text, and the page needs it
 * before the hero is measured, to leave the room for it.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun setupHeroHeight(headline: SetupHeadline): Dp {
    val type = MaterialTheme.typography
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val width = LocalWindowInfo.current.containerSize.width
    return remember(headline.line, type, density, width) {
        with(density) {
            val room = Constraints(maxWidth = (width - TEXT_MARGINS.roundToPx()).coerceAtLeast(0))
            val title = measurer.measure("1", type.emphasizedStatement).size.height
            val line = measurer.measure(headline.line, type.bodyMedium, constraints = room).size.height
            SHAPE_SIZE + HEADLINE_GAP + title.toDp() + LINE_GAP + line.toDp() + BELOW_GAP
        }
    }
}

/**
 * "Is my phone ready?" as one shape and one headline. [collapse] is 0 for the hero and 1 for its place in
 * the app bar, which begins at [barStart] and leaves [barEnd] to the button there. It is read while placing
 * and drawing only, so that scrolling recomposes nothing.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun SetupHero(
    board: SetupBoard,
    headline: SetupHeadline,
    collapse: () -> Float,
    topInset: Dp,
    height: Dp,
    barStart: Dp,
    barEnd: Dp,
    modifier: Modifier = Modifier,
) {
    val appear = fadeIn(setupMotion.defaultEffectsSpec())
    val vanish = fadeOut(setupMotion.fastEffectsSpec())
    val type = MaterialTheme.typography
    Layout(
        content = {
            ReadinessShape(
                step = if (board.isEnrolled) board.open.size else ReadinessSteps.UNPAIRED,
                isReady = board.isReady,
                size = SHAPE_SIZE,
                roll = collapse,
            )
            RollingCount(
                count = headline.count,
                words = headline.words,
                style = if (headline.needsYou) type.emphasizedStatement else type.statement,
                isAnnounced = true,
            )
            AnimatedContent(
                targetState = headline.line,
                transitionSpec = { (appear togetherWith vanish).using(SizeTransform(clip = false)) },
                contentAlignment = Alignment.TopCenter,
                label = "line",
            ) {
                Text(
                    text = it,
                    style = type.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
        },
        modifier = modifier,
    ) { measurables, constraints ->
        val width = constraints.maxWidth
        val loose = Constraints(maxWidth = (width - TEXT_MARGINS.roundToPx()).coerceAtLeast(0))
        val (shape, title, line) = measurables.map { it.measure(loose) }
        val inset = topInset.toPx()
        val bar = SETUP_BAR_HEIGHT.toPx()
        val top = inset + bar
        val titleTop = top + shape.height + HEADLINE_GAP.toPx()
        val titleStart = (barStart + BAR_SHAPE_SIZE + BAR_GAP).toPx()
        // A large font may leave too little room beside the button.
        val titleFit = ((width - titleStart - barEnd.toPx()) / title.width.coerceAtLeast(1)).coerceIn(0.5f, 1f)
        layout(width, (top + height.toPx()).toInt()) {
            shape.placeWithLayer(0, 0) {
                val p = collapse()
                // Shrinks ahead of its way up, so that it never runs into the headline beside it.
                val size = lerp(1f, BAR_SHAPE_SIZE / SHAPE_SIZE, ahead(p))
                transformOrigin = TransformOrigin(0f, 0f)
                scaleX = size
                scaleY = size
                translationX = lerp((width - shape.width) / 2f, barStart.toPx(), p)
                translationY = lerp(top, inset + (bar - BAR_SHAPE_SIZE.toPx()) / 2f, p)
            }
            title.placeWithLayer(0, 0) {
                val p = collapse()
                val size = lerp(1f, titleFit, p)
                transformOrigin = TransformOrigin(0f, 0.5f)
                scaleX = size
                scaleY = size
                translationX = lerp((width - title.width) / 2f, titleStart, ahead(p))
                translationY = lerp(titleTop, inset + (bar - title.height) / 2f, p)
            }
            line.placeWithLayer(0, 0) {
                val p = collapse()
                alpha = (1f - p * 3f).coerceIn(0f, 1f)
                translationX = (width - line.width) / 2f
                translationY = lerp(titleTop + title.height + LINE_GAP.toPx(), top, p)
            }
        }
    }
}

/** Faster than [progress] at first, and there at the same time. */
private fun ahead(progress: Float): Float = 1f - (1f - progress) * (1f - progress)

internal object ReadinessSteps {
    /** By the number of open checks; the last one is for a phone without a server. */
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    val shapes = listOf(
        MaterialShapes.Circle,
        MaterialShapes.Cookie9Sided,
        MaterialShapes.Sunny,
        MaterialShapes.SoftBurst,
        MaterialShapes.Burst,
        MaterialShapes.Boom,
    )
    val UNPAIRED = shapes.lastIndex
}

/**
 * The more is open, the more points. The [step] is one animated position along [ReadinessSteps], so two
 * checks that pass in quick succession are one longer movement and never a jump.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ReadinessShape(
    step: Int,
    isReady: Boolean,
    size: Dp,
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.primary,
    roll: () -> Float = { 0f },
) {
    val target = if (step == ReadinessSteps.UNPAIRED) step else step.coerceIn(0, ReadinessSteps.UNPAIRED - 1)
    val position = remember { Animatable(target.toFloat()) }
    val swell = remember { Animatable(1f) }
    val turn = setupMotion.slowSpatialSpec<Float>()
    val settle = setupMotion.fastSpatialSpec<Float>()
    LaunchedEffect(target) {
        if (position.value != target.toFloat()) position.animateTo(target.toFloat(), turn)
    }
    LaunchedEffect(target) {
        // A push rather than a second target: it takes a check in, and the spring brings it back.
        if (position.value != target.toFloat() || swell.value != 1f) {
            swell.animateTo(1f, settle, initialVelocity = SWELL_PUSH)
        }
    }
    val check = animateFloatAsState(if (isReady) 1f else 0f, setupMotion.slowEffectsSpec(), label = "check")

    val content = contentColorFor(color)
    val morphs = remember { ReadinessSteps.shapes.zipWithNext { rounder, spikier -> Morph(rounder, spikier) } }
    val path = remember { Path() }
    Box(modifier.size(size).clearAndSetSemantics { }, contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            // The spring runs past both ends; the shapes end there.
            val at = position.value.coerceIn(0f, morphs.size.toFloat())
            val index = floor(at).toInt().coerceAtMost(morphs.lastIndex)
            morphs[index].toPath(at - index, path)
            val middle = path.getBounds().center
            rotate(position.value * STEP_TURN - roll() * ROLL_TURN) {
                translate(center.x, center.y) {
                    scale(this.size.minDimension * swell.value, pivot = Offset.Zero) {
                        translate(-middle.x, -middle.y) { drawPath(path, color) }
                    }
                }
            }
        }
        Icon(
            imageVector = Icons.Rounded.Smartphone,
            contentDescription = null,
            tint = content,
            modifier = Modifier
                .size(size * 0.36f)
                .graphicsLayer {
                    alpha = (1f - check.value * 2f).coerceIn(0f, 1f)
                    val shrunk = 1f - 0.4f * check.value
                    scaleX = shrunk
                    scaleY = shrunk
                },
        )
        DrawnCheck({ check.value }, content, Modifier.size(size * 0.44f))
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
    val spatial = setupMotion.defaultSpatialSpec<IntOffset>()
    val size = setupMotion.defaultSpatialSpec<IntSize>()
    val appear = fadeIn(setupMotion.defaultEffectsSpec())
    val vanish = fadeOut(setupMotion.fastEffectsSpec())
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
                val from = initialState
                val to = targetState
                // A number that is new or gone moves with its words.
                val way = if (from == null || to == null || to < from) 1 else -1
                val enter = slideInVertically(spatial) { -it * way * 3 / 4 } + appear
                val exit = slideOutVertically(spatial) { it * way * 3 / 4 } + vanish
                // And it has its room at once, so that the words never run over it.
                val room = if (from == null) snap() else size
                (enter togetherWith exit).using(SizeTransform(clip = false) { _, _ -> room })
            },
            label = "count",
        ) { Text(it?.toString().orEmpty(), style = style) }
        AnimatedContent(
            // With its style: the words that leave keep theirs.
            targetState = words to style,
            transitionSpec = {
                // A new headline takes the way of the numbers; one letter less is not worth a movement.
                val isHeadline = !initialState.first.startsWith(" ") || !targetState.first.startsWith(" ")
                val enter = if (isHeadline) slideInVertically(spatial) { -it * 3 / 4 } + appear else appear
                val exit = if (isHeadline) slideOutVertically(spatial) { it * 3 / 4 } + vanish else vanish
                (enter togetherWith exit).using(SizeTransform(clip = false) { _, _ -> size })
            },
            label = "words",
        ) { (text, textStyle) -> Text(text, style = textStyle, maxLines = 1) }
    }
}

internal val setupMotion: MotionScheme
    @OptIn(ExperimentalMaterial3ExpressiveApi::class)
    @Composable get() = MaterialTheme.motionScheme

internal val SETUP_BAR_HEIGHT = 64.dp
private val SHAPE_SIZE = 184.dp
private val HEADLINE_GAP = 20.dp
private val LINE_GAP = 6.dp
private val BELOW_GAP = 16.dp
private val TEXT_MARGINS = 64.dp

private val BAR_SHAPE_SIZE = 40.dp
private val BAR_GAP = 12.dp

/** Degrees per step, so that each check also moves the shape on like a dial. */
private const val STEP_TURN = 40f

/** Degrees that it rolls on its way into the app bar. */
private const val ROLL_TURN = 120f
private const val SWELL_PUSH = 3.2f
