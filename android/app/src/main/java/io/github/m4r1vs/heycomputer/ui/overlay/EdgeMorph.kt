package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.composer.PILL_HEIGHT
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * How the assistant comes on screen: a drop runs out of the edge at the side key, tears off and floats
 * beside it. Later it flows into the place of the card and the input bar.
 */
@Stable
internal class EdgeMorphState {
    /** Where it flows to, which moves along with the keyboard. */
    var target by mutableStateOf<Rect?>(null)
    private val leaving = Animatable(0f)
    private val tearing = Animatable(0f)
    private val flowing = Animatable(0f)

    /** From inside the edge to where it floats, and a little beyond before it comes to rest. */
    val out: Float get() = leaving.value

    /** From the moment its neck is gone until both ends of that have drawn back. */
    val torn: Float get() = tearing.value
    val flowed: Float get() = flowing.value

    /** The drop has nearly arrived when the content appears on it. */
    val contentAlpha: Float get() = flowed.within(0.68f, 0.86f)

    suspend fun emerge() = coroutineScope {
        launch { leaving.animateTo(1f, spring(dampingRatio = 0.62f, stiffness = 120f)) }
        snapshotFlow { out }.first { it >= TEARS_AT }
        tearing.animateTo(1f, tween(TEAR_MS, easing = LinearOutSlowInEasing))
    }

    suspend fun leaveEdge() {
        snapshotFlow { target != null && torn > 0f }.first { it }
        flowing.animateTo(1f, tween(FLOW_MS, easing = LinearEasing))
    }
}

/**
 * A tap on the drop or a swipe down calls [onOpen] while it listens. [onBeat] is called each time that the
 * shape in it starts to change into the next one.
 */
@Composable
internal fun EdgeMorph(
    state: EdgeMorphState,
    level: () -> Float,
    isListening: Boolean,
    onOpen: () -> Unit,
    onBeat: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val pill = colors.surfaceContainerHighest
    // The one of the two that is light, in both modes: it is on black.
    val shape = if (colors.primary.luminance() > 0.35f) colors.primary else colors.inversePrimary
    val scope = rememberCoroutineScope()
    val open by rememberUpdatedState(onOpen)
    val pulled = remember(state) { Animatable(0f) }
    val loudness by animateFloatAsState(
        level(),
        spring(dampingRatio = 0.6f, stiffness = 420f),
        label = "assistantLoudness",
    )
    val floating = rememberInfiniteTransition(label = "assistantFloating")
    val phase by floating.animateFloat(
        initialValue = 0f,
        targetValue = 2 * PI.toFloat(),
        animationSpec = infiniteRepeatable(tween(FLOAT_MS, easing = LinearEasing)),
        label = "assistantFloating",
    )
    val path = remember { Path() }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val isPortrait = maxHeight > maxWidth
        val center = maxHeight * (if (isPortrait) SIDE_KEY_CENTER else 0.5f)

        Canvas(Modifier.fillMaxSize()) {
            val alpha = 1f - state.flowed.within(0.86f, 1f)
            if (alpha == 0f) return@Canvas
            val drop = Drop(
                edge = size.width,
                center = center.toPx() + pulled.value + sin(phase) * BOB.toPx() * state.torn,
                radius = RADIUS.toPx(),
                rest = REST.toPx(),
                out = state.out,
                torn = state.torn,
                loudness = loudness,
                phase = phase,
            )
            path.rewind()
            val to = state.target
            if (to == null || state.flowed == 0f) {
                drop.trace(path)
            } else {
                val blob = blobOnTheWay(drop.ball, to, state.flowed)
                // Round all the way, until it gets the corners of the card or the pill.
                val round = minOf(blob.height, blob.width) / 2
                val corner = lerp(round, minOf(round, (PILL_HEIGHT / 2).toPx()), state.flowed.within(0.5f, 0.86f))
                val outline = RoundedOutline(blob, corner)
                // What is left at the edge, and the ripples of the ball, go on until they are gone.
                drop.traceRemains(path)
                val settled = state.flowed.within(0f, 0.12f)
                path.trace { lerp(drop.ballAt(2 * PI.toFloat() * it), outline.at(it), settled) }
            }
            drawPath(path, lerp(Color.Black, pill, state.flowed.within(0.25f, 0.72f)), alpha = alpha)
        }

        if (state.flowed < 0.25f) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .offset(y = center - TOUCH / 2)
                    .size(TOUCH)
                    .graphicsLayer {
                        translationY = pulled.value + sin(phase) * BOB.toPx() * state.torn
                        translationX = size.width / 2 - depthOf(state.out, RADIUS.toPx(), REST.toPx())
                        alpha = state.out.within(0.45f, 0.9f) * (1f - state.flowed.within(0f, 0.2f))
                    }
                    .then(
                        if (!isListening) {
                            Modifier
                        } else {
                            Modifier
                                .semantics { contentDescription = "Listening. Tap to type." }
                                .clickable(
                                    interactionSource = remember { MutableInteractionSource() },
                                    indication = null,
                                    onClick = { open() },
                                )
                                .pointerInput(state) {
                                    detectVerticalDragGestures(
                                        onDragEnd = { scope.launch { pulled.animateTo(0f) } },
                                        onDragCancel = { scope.launch { pulled.animateTo(0f) } },
                                    ) { change, amount ->
                                        change.consume()
                                        // It follows downwards, and hardly upwards.
                                        val by = if (amount > 0f || pulled.value > 0f) amount else amount * 0.2f
                                        val next = pulled.value + by
                                        scope.launch { pulled.snapTo(next) }
                                        if (next > SWIPE.toPx()) open()
                                    }
                                }
                        },
                    ),
            ) {
                ListeningShape(
                    color = shape,
                    onBeat = { if (isListening) onBeat() },
                    modifier = Modifier
                        .align(Alignment.Center)
                        .size(44.dp)
                        .graphicsLayer {
                            scaleX = 1f + 0.22f * loudness
                            scaleY = scaleX
                        },
                )
            }
        }
    }
}

/**
 * A ball that has left the edge and becomes [to]. It falls with its lower end first, and gets as wide as
 * [to] only while it lands.
 */
private fun blobOnTheWay(ball: Rect, to: Rect, flowed: Float): Rect {
    val first = Falling.transform(flowed.within(0.08f, 0.74f))
    val last = Falling.transform(flowed.within(0.2f, 0.86f))
    val wide = Falling.transform(flowed.within(0.22f, 0.86f))
    return Rect(
        left = lerp(ball.left, to.left, wide),
        top = lerp(ball.top, to.top, if (to.top > ball.top) last else first),
        right = lerp(ball.right, to.right, wide),
        bottom = lerp(ball.bottom, to.bottom, first),
    )
}

private fun Float.within(start: Float, end: Float): Float = ((this - start) / (end - start)).coerceIn(0f, 1f)

/** How far the middle of the drop is from the edge; at first it is just hidden behind it. */
private fun depthOf(out: Float, radius: Float, rest: Float): Float = lerp(-radius, rest, out)

/**
 * A drop that comes out of the right [edge]. Until it tears off, a neck holds it that is as liquid
 * makes it: the outline follows two circles, which touch both the edge and the ball. They come closer
 * the farther the ball is out, and it tears where they meet.
 *
 * Places are given by their depth, which is the distance from the edge, and how far they are below the
 * middle of the ball.
 */
private class Drop(
    private val edge: Float,
    private val center: Float,
    private val radius: Float,
    private val rest: Float,
    private val out: Float,
    private val torn: Float,
    private val loudness: Float,
    private val phase: Float,
) {
    private val depth = depthOf(if (torn == 0f) out.coerceAtMost(TEARS_AT) else out, radius, rest)
    private val tearDepth = depthOf(TEARS_AT, radius, rest)

    /** The radius with which the two circles touch each other when the ball is at [tearDepth]. */
    private val tearNeck = (tearDepth + radius) - sqrt(2 * radius * (tearDepth + radius))
    private val neck = lerp(
        radius * 1.4f,
        tearNeck,
        ((depth + radius) / (tearDepth + radius)).coerceIn(0f, 1f),
    )
    private val apart = sqrt(((radius + neck) * (radius + neck) - (depth - neck) * (depth - neck)).coerceAtLeast(0f))

    val ball: Rect get() = Rect(Offset(edge - depth, center), radius)

    fun trace(path: Path) = if (torn == 0f) traceHanging(path) else { traceRemains(path); traceBall(path) }

    private fun traceHanging(path: Path) {
        val angle = atan2(apart, depth - neck)
        path.moveTo(edge, center - apart)
        arc(path, neck, -apart, neck, PI.toFloat(), angle)
        arc(path, depth, 0f, radius, angle - PI.toFloat(), PI.toFloat() - angle)
        arc(path, neck, apart, neck, -angle, -PI.toFloat())
        path.close()
    }

    /** The end of the neck that stays behind draws back into the edge. */
    fun traceRemains(path: Path) {
        val left = 1f - torn.within(0f, 0.8f)
        if (torn == 0f || left == 0f) return
        val half = tearNeck * (0.5f + 0.5f * left)
        path.moveTo(edge, center - half)
        path.quadraticTo(edge, center - half * 0.2f, edge - tearNeck * left, center)
        path.quadraticTo(edge, center + half * 0.2f, edge, center + half)
        path.close()
    }

    private fun traceBall(path: Path) = path.trace { ballAt(2 * PI.toFloat() * it) }

    /** The outline of the free ball, from the side of the edge upwards. It trembles with the voice. */
    fun ballAt(angle: Float): Offset {
        val ripple = sin(2 * angle + phase * 2) * (0.012f + 0.035f * loudness) +
            sin(3 * angle - phase * 3) * (0.008f + 0.03f * loudness)
        // The other end of the neck: a tip that draws back into the ball.
        val fromTip = minOf(angle, 2 * PI.toFloat() - angle) / TIP_ANGLE
        val tip = if (fromTip < 1f) (1f - fromTip) * (1f - fromTip) * (1f - torn.within(0f, 0.9f)) else 0f
        val reach = radius * (1f + torn * (ripple + 0.14f * loudness)) + tip * (tearDepth - radius - tearNeck)
        return Offset(edge - depth + reach * cos(angle), center - reach * sin(angle))
    }

    private fun arc(path: Path, depth: Float, below: Float, radius: Float, from: Float, to: Float) {
        for (index in 0..ARC_POINTS) {
            val angle = lerp(from, to, index / ARC_POINTS.toFloat())
            path.lineTo(edge - depth - radius * cos(angle), center + below + radius * sin(angle))
        }
    }
}

/** The outline of a rounded rectangle, from the middle of its right side upwards. */
private class RoundedOutline(private val rect: Rect, private val corner: Float) {
    private val arc = corner * PI.toFloat() / 2
    private val flat = rect.width - 2 * corner
    private val upright = rect.height - 2 * corner
    private val length = 2 * flat + 2 * upright + 4 * arc

    fun at(way: Float): Offset {
        var left = way.coerceIn(0f, 1f) * length
        if (left <= upright / 2) return Offset(rect.right, rect.center.y - left)
        left -= upright / 2
        if (left <= arc) return onArc(rect.right - corner, rect.top + corner, 0f, left)
        left -= arc
        if (left <= flat) return Offset(rect.right - corner - left, rect.top)
        left -= flat
        if (left <= arc) return onArc(rect.left + corner, rect.top + corner, 90f, left)
        left -= arc
        if (left <= upright) return Offset(rect.left, rect.top + corner + left)
        left -= upright
        if (left <= arc) return onArc(rect.left + corner, rect.bottom - corner, 180f, left)
        left -= arc
        if (left <= flat) return Offset(rect.left + corner + left, rect.bottom)
        left -= flat
        if (left <= arc) return onArc(rect.right - corner, rect.bottom - corner, 270f, left)
        left -= arc
        return Offset(rect.right, rect.bottom - corner - left)
    }

    private fun onArc(x: Float, y: Float, from: Float, along: Float): Offset {
        val angle = Math.toRadians(from.toDouble()).toFloat() + along / corner
        return Offset(x + corner * cos(angle), y - corner * sin(angle))
    }
}

private inline fun Path.trace(at: (Float) -> Offset) {
    for (index in 0..POINTS) {
        val point = at(index / POINTS.toFloat())
        if (index == 0) moveTo(point.x, point.y) else lineTo(point.x, point.y)
    }
    close()
}

/**
 * Where the middle of the side key is on the display's right edge, from its top, measured on a picture
 * of the Galaxy S24 Ultra. Android has a value for it, but Samsung left that at its default.
 */
private const val SIDE_KEY_CENTER = 0.413f

private val RADIUS = 30.dp

/** From the edge to the middle of the drop, when it floats. */
private val REST = 50.dp
private val BOB = 2.5.dp
private val TOUCH = 96.dp
private val SWIPE = 56.dp

/** How far out the drop is when it tears off. */
private const val TEARS_AT = 0.94f
private const val TIP_ANGLE = 0.6f
private const val ARC_POINTS = 40
private const val POINTS = 320
private const val TEAR_MS = 280
private const val FLOAT_MS = 3_200
private const val FLOW_MS = 640
private val Falling = CubicBezierEasing(0.35f, 0f, 0.1f, 1f)
