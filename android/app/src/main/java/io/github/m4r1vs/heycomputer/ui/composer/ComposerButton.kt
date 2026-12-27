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
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.ui.components.rememberBeatClock
import kotlin.math.roundToInt

enum class ComposerAction { DICTATE, STOP, SEND, CANCEL }

/** Text to send comes first, so that a follow-up can be sent while a turn runs. */
internal fun composerAction(isListening: Boolean, hasText: Boolean, canCancel: Boolean): ComposerAction = when {
    isListening -> ComposerAction.STOP
    hasText -> ComposerAction.SEND
    canCancel -> ComposerAction.CANCEL
    else -> ComposerAction.DICTATE
}

/**
 * One button for all actions: its shape, size, color and icon change into those of the next [action].
 * It takes the whole end of the bar, so that a touch beside its shape counts too.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ComposerButton(
    action: ComposerAction,
    enabled: Boolean,
    label: String,
    /** Whether it stands still where it would turn. */
    isStill: Boolean,
    loudness: () -> Float,
    /** The burst of [ComposerAction.STOP] turned by one of its points. */
    onStopBeat: () -> Unit,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val motion = MaterialTheme.motionScheme
    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.collectIsPressedAsState()

    val goal = if (isPressed) action.pressedShape else action.shape
    val morph = remember { ButtonMorph(goal, action.turns && !isPressed) }
    val progress = remember { Animatable(1f) }
    // Where its middle is, from the end of the bar.
    val middle by animateFloatAsState(action.middle.value, motion.defaultSpatialSpec(), label = "composerButtonMiddle")
    LaunchedEffect(goal) {
        if (!morph.lead(goal, action.turns && !isPressed, progress.value)) return@LaunchedEffect
        progress.snapTo(0f)
        progress.animateTo(1f, if (isPressed) motion.fastSpatialSpec() else motion.defaultSpatialSpec())
    }

    // It turns while something is going on: a dictation, or a turn that can be cancelled.
    val clock = if (action.turns) {
        rememberBeatClock(BEAT_MS, startMs = (morph.turned * TURN_MS).toLong(), isRunning = !isStill) {
            if (action == ComposerAction.STOP) onStopBeat()
        }
    } else {
        null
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
    val touch by animateFloatAsState(if (isPressed) 0.12f else 0f, motion.fastEffectsSpec(), label = "composerTouch")
    val path = remember { Path() }

    Box(
        modifier = modifier
            .size(width = action.middle * 2, height = PILL_HEIGHT)
            .drawBehind {
                if (clock != null) morph.turned = clock.longValue % TURN_MS / TURN_MS.toFloat()
                morph.trace(
                    path = path,
                    x = size.width - middle.dp.toPx(),
                    y = size.height / 2,
                    scale = density * (1f + LOUDER * loudness()),
                    progress = progress.value,
                )
                drawPath(path, container)
                if (touch > 0f) drawPath(path, content, alpha = touch)
            }
            .clickable(
                interactionSource = interactions,
                // The shape itself answers.
                indication = null,
                enabled = enabled,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.CenterEnd,
    ) {
        AnimatedContent(
            targetState = action to label,
            modifier = Modifier
                .offset { IntOffset((STOP_ICON.toPx() / 2 - middle.dp.toPx()).roundToInt(), 0) }
                .size(STOP_ICON),
            contentAlignment = Alignment.Center,
            transitionSpec = {
                (scaleIn(motion.defaultSpatialSpec(), initialScale = 0.3f) + fadeIn(motion.fastEffectsSpec()))
                    .togetherWith(
                        scaleOut(motion.fastSpatialSpec(), targetScale = 0.3f) + fadeOut(motion.fastEffectsSpec()),
                    )
            },
            label = "composerIcon",
        ) { (current, currentLabel) ->
            Icon(
                imageVector = current.icon,
                contentDescription = currentLabel,
                tint = content,
                modifier = Modifier.size(if (current == ComposerAction.STOP) STOP_ICON else ICON),
            )
        }
    }
}

/** What the text beside the button leaves free for it. */
internal val ComposerAction.width: Dp
    get() = middle + (if (this == ComposerAction.SEND) SEND_WIDTH else PILL_HEIGHT - BUTTON_INSET * 2) / 2

private val ComposerAction.middle: Dp
    get() = if (this == ComposerAction.SEND) BUTTON_INSET + SEND_WIDTH / 2 else PILL_HEIGHT / 2

private val ComposerAction.turns: Boolean
    get() = this == ComposerAction.STOP || this == ComposerAction.CANCEL

/**
 * To speak is round, as the bar is then; to send is a wide key that fits into the corner of the bar
 * while it is typed in; and what goes on turns.
 */
private val ComposerAction.shape: ButtonShape
    get() = when (this) {
        ComposerAction.DICTATE -> Shapes.dictate
        ComposerAction.STOP -> Shapes.stop
        ComposerAction.SEND -> Shapes.send
        ComposerAction.CANCEL -> Shapes.cancel
    }

private val ComposerAction.pressedShape: ButtonShape
    get() = when (this) {
        ComposerAction.DICTATE, ComposerAction.CANCEL -> Shapes.pressed
        ComposerAction.STOP -> Shapes.stopPressed
        ComposerAction.SEND -> Shapes.sendPressed
    }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private object Shapes {
    val dictate = ButtonShape.rectangle(56f, 56f, 28f)
    val stop = ButtonShape.polygon(MaterialShapes.SoftBurst, 68f)
    val send = ButtonShape.rectangle(72f, 56f, 16f)
    val cancel = ButtonShape.polygon(MaterialShapes.Cookie9Sided, 56f)
    val pressed = ButtonShape.rectangle(60f, 54f, 16f)
    val stopPressed = ButtonShape.rectangle(62f, 62f, 20f)
    val sendPressed = ButtonShape.rectangle(78f, 54f, 27f)
}

private val ComposerAction.icon: ImageVector
    get() = when (this) {
        ComposerAction.DICTATE -> Icons.Rounded.Mic
        ComposerAction.STOP -> Icons.Rounded.Stop
        ComposerAction.SEND -> Icons.Rounded.ArrowUpward
        ComposerAction.CANCEL -> Icons.Rounded.Close
    }

private val ICON = 28.dp

/** The one to hit in a hurry. */
private val STOP_ICON = 38.dp
private val SEND_WIDTH = 72.dp
private const val LOUDER = 0.1f
private const val TURN_MS = 9_000L

/** From one of the ten points of [MaterialShapes.SoftBurst] to the next. */
private const val BEAT_MS = TURN_MS / 10
