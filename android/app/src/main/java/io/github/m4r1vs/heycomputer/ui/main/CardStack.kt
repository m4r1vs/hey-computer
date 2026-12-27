package io.github.m4r1vs.heycomputer.ui.main

import androidx.activity.BackEventCompat
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.lerp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * [base] with at most one [card] over it.
 *
 * The back gesture pulls the card aside as Android does it with whole activities, and shows [base]
 * underneath. So [base] stays composed below a card, which also keeps its scroll position. The gesture
 * calls [onBack] only when it is completed: a cancelled one leaves the card and its state alone.
 *
 * The [dock] belongs to [base] and to those cards that [usesDock] names. It lies over them and does not
 * move with them; any other card covers it.
 */
@Composable
internal fun <T : Any> CardStack(
    card: T?,
    canGoBack: Boolean,
    onBack: () -> Unit,
    base: @Composable () -> Unit,
    usesDock: (T) -> Boolean,
    dock: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable (T) -> Unit,
) {
    val scope = rememberCoroutineScope()
    // The card on screen, which is still the last one while that slides out.
    var shown by remember { mutableStateOf(card) }
    val away = remember { Animatable(0f) }
    val pull = remember { Animatable(0f) }
    var side by remember { mutableFloatStateOf(1f) }

    LaunchedEffect(card) {
        if (card != null) {
            if (shown == null) {
                side = 1f
                pull.snapTo(0f)
                away.snapTo(1f)
            }
            shown = card
            launch { pull.animateTo(0f, tween(ENTER_MS, easing = EmphasizedDecelerate)) }
            away.animateTo(0f, tween(ENTER_MS, easing = EmphasizedDecelerate))
        } else if (shown != null) {
            away.animateTo(1f, tween(EXIT_MS, easing = EmphasizedDecelerate))
            shown = null
            pull.snapTo(0f)
        }
    }

    PredictiveBackHandler(enabled = card != null && canGoBack) { events ->
        try {
            events.collect { event ->
                side = if (event.swipeEdge == BackEventCompat.EDGE_RIGHT) -1f else 1f
                pull.snapTo(BackGesture.transform(event.progress))
            }
            onBack()
        } catch (e: CancellationException) {
            // This coroutine is cancelled as well, so the way back needs another one.
            scope.launch { pull.animateTo(0f, tween(EXIT_MS, easing = EmphasizedDecelerate)) }
            throw e
        }
    }

    Box(modifier.fillMaxSize()) {
        val hidden = Modifier.clearAndSetSemantics {}
        val covered = if (shown != null) hidden else Modifier
        Box(Modifier.fillMaxSize().then(covered)) { base() }

        val isDockOnTop = shown?.let(usesDock) ?: true
        Box(
            Modifier
                .fillMaxWidth()
                .align(Alignment.BottomCenter)
                .zIndex(if (isDockOnTop) 1f else 0f)
                .then(if (isDockOnTop) Modifier else hidden),
        ) {
            dock()
        }

        shown?.let { current ->
            Box(
                Modifier
                    .fillMaxSize()
                    .drawBehind { drawRect(Color.Black, alpha = SCRIM_ALPHA * (1f - away.value)) },
            )
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer {
                        val pulled = pull.value
                        val scale = 1f - PULL_SHRINK * pulled
                        scaleX = scale
                        scaleY = scale
                        // Pulled all the way, the card stops 8 dp before the edge.
                        val pullShift = pulled * (size.width * PULL_SHRINK / 2f - 8.dp.toPx())
                        translationX = side * (away.value * size.width + pullShift)
                        val isMoved = pulled > 0f || away.value > 0f
                        clip = isMoved
                        if (isMoved) {
                            val corner = lerp(0.dp, 32.dp, (maxOf(pulled, away.value) * 4f).coerceAtMost(1f))
                            shape = RoundedCornerShape(corner)
                            shadowElevation = 8.dp.toPx()
                        }
                    },
            ) {
                content(current)
            }
        }
    }
}

private val EmphasizedDecelerate = CubicBezierEasing(0.05f, 0.7f, 0.1f, 1f)
private val BackGesture = CubicBezierEasing(0.1f, 0.1f, 0f, 1f)
private const val ENTER_MS = 400
private const val EXIT_MS = 250
private const val SCRIM_ALPHA = 0.32f
private const val PULL_SHRINK = 0.1f
