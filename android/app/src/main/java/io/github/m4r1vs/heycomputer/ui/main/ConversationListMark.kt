package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.QuestionMark
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.graphics.shapes.Morph
import io.github.m4r1vs.heycomputer.ui.theme.needsYou
import io.github.m4r1vs.heycomputer.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYou
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.question
import kotlin.math.ceil
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * What a conversation is doing, as one of Material's shapes. It turns and changes while the conversation runs, at
 * once when there is a new [step]; it is large and still with a question; and a small circle while it waits.
 * The [seed] keeps those of two rows from being the same. It rests unless it [isVisible].
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ConversationMark(
    phase: ConversationPhase,
    isOpen: Boolean,
    step: String,
    seed: Int,
    isVisible: Boolean,
    modifier: Modifier,
    askSize: Dp = 42.dp,
) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val now by rememberUpdatedState(Triple(phase, step, isVisible))
    val initial = remember { shapeFor(phase, seed) }
    var morph by remember { mutableStateOf(Morph(initial, initial)) }
    val change = remember { Animatable(1f) }
    val angle = remember { Animatable(0f) }

    LaunchedEffect(Unit) {
        var last = initial
        var beat = seed
        while (true) {
            val seen = now
            val next = shapeFor(seen.first, beat)
            if (next !== last) {
                // From a whole shape to a whole shape: a change that comes in between waits for this one to settle.
                morph = Morph(last, next)
                change.snapTo(0f)
                change.animateTo(1f, motion.defaultSpatialSpec())
                last = next
            }
            if (seen.first == ConversationPhase.RUNS && seen.third && canMove()) {
                withTimeoutOrNull(SHAPE_MS) { snapshotFlow { now }.first { it != seen } }
                beat++
            } else {
                snapshotFlow { now }.first { it != seen }
            }
        }
    }
    val isTurning = phase == ConversationPhase.RUNS && isVisible
    LaunchedEffect(isTurning) {
        if (isTurning) {
            // No spring turns forever at one speed.
            while (canMove()) angle.animateTo(angle.value + 360f, tween(TURN_MS, easing = LinearEasing))
        } else {
            // On to where the shape with nine sides stands upright.
            angle.animateTo(ceil(angle.value / 40f) * 40f, motion.slowSpatialSpec())
        }
    }

    val size by animateDpAsState(
        when (phase) {
            ConversationPhase.ASKS -> askSize
            ConversationPhase.RUNS -> 32.dp
            ConversationPhase.WAITS -> 14.dp
            ConversationPhase.DONE -> 0.dp
        },
        motion.defaultSpatialSpec(),
        label = "markSize",
    )
    val color by animateColorAsState(
        when (phase) {
            // In a dark theme the color of a question is nearly that of the open row.
            ConversationPhase.ASKS -> if (isOpen) colors.onNeedsYouContainer else colors.needsYou
            ConversationPhase.WAITS -> colors.outlineVariant
            ConversationPhase.RUNS, ConversationPhase.DONE -> colors.primary
        },
        motion.defaultEffectsSpec(),
        label = "markColor",
    )
    val asks by animateFloatAsState(
        if (phase == ConversationPhase.ASKS) 1f else 0f,
        motion.defaultSpatialSpec(),
        label = "asks",
    )
    val path = remember { Path() }

    Box(modifier, Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val diameter = size.toPx()
            if (diameter <= 0f) return@Canvas
            morph.toPath(change.value, path)
            val middle = path.getBounds().center
            rotate(angle.value) {
                translate(center.x, center.y) {
                    scale(diameter, diameter, Offset.Zero) {
                        translate(-middle.x, -middle.y) { drawPath(path, color) }
                    }
                }
            }
        }
        if (asks > 0.01f) {
            Icon(
                Icons.Rounded.QuestionMark,
                contentDescription = null,
                tint = if (isOpen) colors.needsYouContainer else colors.onNeedsYou,
                modifier = Modifier.size(askSize * 0.52f).scale(asks).alpha(asks.coerceIn(0f, 1f)),
            )
        }
    }
}

/** Not when the system's animations are off: what has no end would then jump in every frame. */
private suspend fun canMove(): Boolean = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private fun shapeFor(phase: ConversationPhase, beat: Int) = when (phase) {
    ConversationPhase.ASKS -> MaterialShapes.Cookie9Sided
    ConversationPhase.RUNS -> RUNNING[beat % RUNNING.size]
    ConversationPhase.WAITS, ConversationPhase.DONE -> MaterialShapes.Circle
}

/** Those of the thinking wave that can still be told apart when they are this small. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val RUNNING = listOf(
    MaterialShapes.Clover4Leaf,
    MaterialShapes.Sunny,
    MaterialShapes.Pentagon,
    MaterialShapes.SoftBurst,
    MaterialShapes.Cookie4Sided,
)

private const val SHAPE_MS = 1_800L
private const val TURN_MS = 12_000
