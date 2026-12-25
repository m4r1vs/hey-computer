package io.github.m4r1vs.heycomputer.ui.composer

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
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
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Mic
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
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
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
import kotlinx.coroutines.flow.drop

enum class ComposerAction { DICTATE, STOP, SEND, CANCEL }

/** One button for all actions: its shape, color and icon change into those of the next [action]. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ComposerButton(
    action: ComposerAction,
    enabled: Boolean,
    label: String,
    level: () -> Float,
    /** The burst of [ComposerAction.STOP] turned by one of its points. */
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
            action == ComposerAction.DICTATE -> colors.primaryContainer
            action == ComposerAction.CANCEL -> colors.errorContainer
            else -> colors.primary
        },
        motion.defaultEffectsSpec(),
        label = "composerButtonContainer",
    )
    val content by animateColorAsState(
        when {
            !enabled -> colors.onSurface.copy(alpha = 0.38f)
            action == ComposerAction.DICTATE -> colors.onPrimaryContainer
            action == ComposerAction.CANCEL -> colors.onErrorContainer
            else -> colors.onPrimary
        },
        motion.defaultEffectsSpec(),
        label = "composerButtonContent",
    )

    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.collectIsPressedAsState()
    val press by animateFloatAsState(if (isPressed) 0.86f else 1f, motion.fastSpatialSpec(), label = "composerPress")
    val loudness by animateFloatAsState(level(), motion.fastSpatialSpec(), label = "composerLoudness")
    // It turns while something is going on: a dictation, or a turn that can be cancelled.
    val turn = if (action == ComposerAction.STOP || action == ComposerAction.CANCEL) {
        rememberInfiniteTransition(label = "composerTurn").animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(tween(TURN_MS, easing = LinearEasing)),
            label = "composerTurn",
        )
    } else {
        null
    }
    val stopBeat by rememberUpdatedState(onStopBeat)
    LaunchedEffect(action, turn) {
        if (action != ComposerAction.STOP || turn == null) return@LaunchedEffect
        snapshotFlow { (turn.value * BURST_POINTS / 360f).toInt() }.drop(1).collect { stopBeat() }
    }
    val path = remember { Path() }

    Box(
        modifier = modifier
            .size(BUTTON_SIZE)
            .drawBehind {
                val size = press * (1f + 0.12f * loudness)
                rotate((turn?.value ?: 0f) + (progress.value - 1f) * 90f) {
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

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val ComposerAction.shape: RoundedPolygon
    get() = when (this) {
        ComposerAction.DICTATE -> MaterialShapes.Circle
        ComposerAction.STOP -> MaterialShapes.SoftBurst
        ComposerAction.SEND -> MaterialShapes.Cookie4Sided
        ComposerAction.CANCEL -> MaterialShapes.Cookie9Sided
    }

private val ComposerAction.icon: ImageVector
    get() = when (this) {
        ComposerAction.DICTATE -> Icons.Rounded.Mic
        ComposerAction.STOP -> Icons.Rounded.Stop
        ComposerAction.SEND -> Icons.Rounded.ArrowUpward
        ComposerAction.CANCEL -> Icons.Rounded.Close
    }

private const val TURN_MS = 9_000

/** Of [MaterialShapes.SoftBurst]. */
private const val BURST_POINTS = 10
