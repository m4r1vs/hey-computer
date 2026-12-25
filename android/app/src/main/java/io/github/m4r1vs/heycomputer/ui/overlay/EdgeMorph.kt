package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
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
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.LoadingIndicator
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
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.composer.PILL_HEIGHT
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * How the assistant comes on screen: a drop swells out of the edge at the side key, and later flows
 * into the place of the card and the input bar.
 */
@Stable
internal class EdgeMorphState {
    /** Where it flows to, which moves along with the keyboard. */
    var target by mutableStateOf<Rect?>(null)
    private val swelling = Animatable(0f)
    private val flowing = Animatable(0f)

    val opened: Float get() = swelling.value
    val flowed: Float get() = flowing.value

    /** The drop has nearly arrived when the content appears on it. */
    val contentAlpha: Float get() = flowed.within(0.68f, 0.86f)

    suspend fun emerge() {
        swelling.animateTo(1f, spring(dampingRatio = 0.55f, stiffness = Spring.StiffnessMediumLow))
    }

    suspend fun leaveEdge() {
        snapshotFlow { target }.first { it != null }
        flowing.animateTo(1f, tween(FLOW_MS, easing = LinearEasing))
    }
}

/** A tap on the drop or a swipe down calls [onOpen] while it listens. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun EdgeMorph(
    state: EdgeMorphState,
    level: () -> Float,
    isListening: Boolean,
    onOpen: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val drop = colors.primaryContainer
    val pill = colors.surfaceContainerHighest
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val open by rememberUpdatedState(onOpen)
    val pulled = remember(state) { Animatable(0f) }
    val loudness by animateFloatAsState(
        level(),
        spring(dampingRatio = 0.6f, stiffness = 420f),
        label = "assistantLoudness",
    )
    val path = remember { Path() }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val isPortrait = maxHeight > maxWidth
        val center = maxHeight * (if (isPortrait) SIDE_KEY_CENTER else 0.5f)

        Canvas(Modifier.fillMaxSize()) {
            val alpha = 1f - state.flowed.within(0.86f, 1f)
            if (alpha == 0f) return@Canvas
            val from = Drop(
                edge = size.width,
                center = center.toPx() + pulled.value,
                depth = DEPTH.toPx() * state.opened * (1f + 0.22f * loudness),
                half = HALF_HEIGHT.toPx() * (0.6f + 0.4f * state.opened) * (1f + 0.08f * loudness),
            )
            val to = state.target
            path.rewind()
            if (to == null || state.flowed == 0f) {
                path.trace { from.at(it, ON_EDGE) }
            } else {
                val blob = blobOnTheWay(from.ball(BALL.toPx()), to, state.flowed)
                // Round all the way, until it gets the corners of the card or the pill.
                val round = minOf(blob.height, blob.width) / 2
                val corner = lerp(round, minOf(round, (PILL_HEIGHT / 2).toPx()), state.flowed.within(0.5f, 0.86f))
                val outline = RoundedOutline(blob, corner)
                val released = FastOutSlowInEasing.transform(state.flowed.within(0f, 0.42f))
                path.trace { lerp(from.at(it, outline.rightSide), outline.at(it), released) }
            }
            drawPath(path, lerp(drop, pill, state.flowed.within(0.2f, 0.8f)), alpha = alpha)
        }

        if (state.flowed < 0.35f) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .offset(y = center - HALF_HEIGHT)
                    .size(width = DEPTH + 12.dp, height = HALF_HEIGHT * 2)
                    .graphicsLayer {
                        translationY = pulled.value
                        alpha = (state.opened * (1f - state.flowed / 0.2f)).coerceIn(0f, 1f)
                        translationX = (1f - state.opened) * size.width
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
                LoadingIndicator(
                    color = colors.onPrimaryContainer,
                    modifier = Modifier
                        .align(Alignment.CenterEnd)
                        .offset(x = (-12).dp)
                        .size(52.dp)
                        .graphicsLayer {
                            scaleX = 1f + 0.3f * loudness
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

/** A drop that hangs on the right [edge], with a foot that runs out into it. */
private class Drop(
    private val edge: Float,
    private val center: Float,
    private val depth: Float,
    private val half: Float,
) {
    /** What is left of it when it lets go of the edge. */
    fun ball(radius: Float) = Rect(Offset(edge - depth * 0.55f, center), radius)

    /**
     * Along the outline, from the middle of the edge upwards and back from below. The first and the last
     * [onEdge] of the way follow the edge.
     */
    fun at(way: Float, onEdge: Float): Offset = when {
        way < onEdge -> Offset(edge, center - half * way / onEdge)
        way > 1 - onEdge -> Offset(edge, center + half * (1 - way) / onEdge)
        else -> {
            val angle = PI.toFloat() * (way - onEdge) / (1 - 2 * onEdge)
            val bulge = sin(angle)
            Offset(edge - depth * bulge * bulge * bulge, center - half * cos(angle))
        }
    }
}

/** The outline of a rounded rectangle, in the same direction as that of a [Drop]. */
private class RoundedOutline(private val rect: Rect, private val corner: Float) {
    private val arc = corner * PI.toFloat() / 2
    private val flat = rect.width - 2 * corner
    private val upright = rect.height - 2 * corner
    private val length = 2 * flat + 2 * upright + 4 * arc

    /** The part of the way up to the end of the upper right corner. */
    val rightSide: Float = (upright / 2 + arc) / length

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

private val DEPTH = 84.dp
private val HALF_HEIGHT = 96.dp
private val BALL = 34.dp
private val SWIPE = 56.dp

/** The part of the outline that [Drop] draws along the edge while it only hangs there. */
private const val ON_EDGE = 0.05f
private const val POINTS = 320
private const val FLOW_MS = 640
private val Falling = CubicBezierEasing(0.35f, 0f, 0.1f, 1f)
