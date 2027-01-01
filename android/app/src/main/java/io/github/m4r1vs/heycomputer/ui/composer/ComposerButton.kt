package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ripple
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.graphics.shapes.Morph
import androidx.graphics.shapes.RoundedPolygon
import io.github.m4r1vs.heycomputer.ui.components.rememberBeatClock
import io.github.m4r1vs.heycomputer.ui.theme.question

enum class ComposerAction {
    DICTATE,

    /** Ends the dictation. */
    HEARD,
    SEND,

    /** What is sent waits for the end of the running turn. */
    QUEUE,

    /** What is sent answers the open question. */
    ANSWER,

    /** Ends the running turn. */
    STOP,

    /** The same in the overlay. */
    CANCEL,
}

/** Text to send comes first, so that a follow-up can be sent while a turn runs. */
internal fun composerAction(
    isListening: Boolean,
    hasText: Boolean,
    sendAs: ComposerAction = ComposerAction.SEND,
    cancelAs: ComposerAction? = null,
): ComposerAction = when {
    isListening -> ComposerAction.HEARD
    hasText -> sendAs
    else -> cancelAs ?: ComposerAction.DICTATE
}

/** One button for all actions: its shape, color and icon change into those of the next [action]. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ComposerButton(
    action: ComposerAction,
    enabled: Boolean,
    label: String,
    /** Whether it stands still where it would turn. */
    isStill: Boolean,
    loudness: () -> Float,
    /** The burst of [ComposerAction.HEARD] turned by one of its points. */
    onStopBeat: () -> Unit,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val motion = MaterialTheme.motionScheme
    var shown by remember { mutableStateOf(action) }
    var morph by remember { mutableStateOf(Morph(action.shape, action.shape)) }
    val progress = remember { Animatable(1f) }
    LaunchedEffect(action) {
        if (action == shown) return@LaunchedEffect
        progress.snapTo(0f)
        morph = Morph(shown.shape, action.shape)
        shown = action
        progress.animateTo(1f, motion.slowSpatialSpec())
    }

    val colors = MaterialTheme.colorScheme
    val container by animateColorAsState(
        when {
            !enabled -> colors.onSurface.copy(alpha = 0.1f)
            action == ComposerAction.DICTATE || action == ComposerAction.STOP -> colors.primaryContainer
            action == ComposerAction.CANCEL -> colors.secondaryContainer
            else -> colors.primary
        },
        motion.defaultEffectsSpec(),
        label = "composerButtonContainer",
    )
    val content by animateColorAsState(
        when {
            !enabled -> colors.onSurface.copy(alpha = 0.38f)
            action == ComposerAction.DICTATE || action == ComposerAction.STOP -> colors.onPrimaryContainer
            action == ComposerAction.CANCEL -> colors.onSecondaryContainer
            else -> colors.onPrimary
        },
        motion.defaultEffectsSpec(),
        label = "composerButtonContent",
    )

    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.collectIsPressedAsState()
    val press by animateFloatAsState(if (isPressed) 0.86f else 1f, motion.fastSpatialSpec(), label = "composerPress")
    // It turns while something is going on: a dictation, or a turn that can be cancelled.
    val turn = if (action == ComposerAction.HEARD || action.endsTurn) {
        rememberBeatClock(TURN_MS / BURST_POINTS, isRunning = !isStill) {
            if (action == ComposerAction.HEARD) onStopBeat()
        }
    } else {
        null
    }
    val path = remember { Path() }

    Box(
        modifier = modifier
            .size(BUTTON_SIZE)
            .drawBehind {
                val size = press * (1f + LOUDER * loudness())
                val turned = (turn?.longValue ?: 0L) % TURN_MS * 360f / TURN_MS
                rotate(turned + (progress.value - 1f) * 90f) {
                    scale(size) {
                        scale(this.size.width, this.size.height, pivot = Offset.Zero) {
                            drawPath(morph.toPath(progress.value, path), container)
                        }
                    }
                }
            }
            .clip(CircleShape)
            .clickable(
                interactionSource = interactions,
                indication = ripple(),
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.Center,
    ) {
        AnimatedContent(
            targetState = action to label,
            transitionSpec = {
                (scaleIn(motion.defaultSpatialSpec(), initialScale = 0.3f) + fadeIn(motion.fastEffectsSpec()))
                    .togetherWith(
                        scaleOut(motion.fastSpatialSpec(), targetScale = 0.3f) + fadeOut(motion.fastEffectsSpec()),
                    )
            },
            label = "composerIcon",
        ) { (current, currentLabel) ->
            Icon(imageVector = current.icon, contentDescription = currentLabel, tint = content)
        }
    }
}

private val ComposerAction.endsTurn get() = this == ComposerAction.STOP || this == ComposerAction.CANCEL

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val ComposerAction.shape: RoundedPolygon
    get() = when (this) {
        ComposerAction.DICTATE -> MaterialShapes.Circle
        ComposerAction.HEARD, ComposerAction.STOP -> MaterialShapes.SoftBurst
        ComposerAction.SEND, ComposerAction.ANSWER -> MaterialShapes.Cookie4Sided
        ComposerAction.QUEUE -> MaterialShapes.Pill
        ComposerAction.CANCEL -> MaterialShapes.Cookie9Sided
    }

private val ComposerAction.icon: ImageVector
    get() = when (this) {
        ComposerAction.DICTATE -> Icons.Rounded.Mic
        ComposerAction.HEARD, ComposerAction.STOP -> Icons.Rounded.Stop
        ComposerAction.SEND -> Icons.Rounded.ArrowUpward
        ComposerAction.QUEUE -> Icons.Rounded.Schedule
        ComposerAction.ANSWER -> Icons.Rounded.Check
        ComposerAction.CANCEL -> Icons.Rounded.Close
    }

internal val BUTTON_SIZE = 48.dp
private const val LOUDER = 0.12f
private const val TURN_MS = 9_000L

/** Of [MaterialShapes.SoftBurst]. */
private const val BURST_POINTS = 10L
