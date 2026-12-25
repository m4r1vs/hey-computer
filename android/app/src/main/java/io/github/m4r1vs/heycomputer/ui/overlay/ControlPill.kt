package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.control.PhoneControl
import io.github.m4r1vs.heycomputer.control.PhoneDeed
import io.github.m4r1vs.heycomputer.ui.components.ComputerEyes
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
import kotlinx.coroutines.delay

/**
 * Tells that the assistant controls the phone, and what it does. A tap on it offers to stop that. It
 * leaves when [control] gets `null`, and calls [onGone] then. [onPlaced] gets where in the window it is.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun ControlPill(
    control: PhoneControl?,
    onStop: () -> Unit,
    onPlaced: (Rect) -> Unit,
    onGone: () -> Unit,
) {
    val motion = MaterialTheme.motionScheme
    var shown by remember { mutableStateOf(control) }
    if (control != null) shown = control
    val gone by rememberUpdatedState(onGone)
    val current = shown
    if (current == null) {
        LaunchedEffect(Unit) { gone() }
        return
    }

    val presence = remember { Animatable(0f) }
    LaunchedEffect(control == null) {
        if (control != null) {
            presence.animateTo(1f, motion.slowSpatialSpec())
        } else {
            presence.animateTo(0f, motion.fastEffectsSpec())
            gone()
        }
    }

    // It goes back to the word by itself, so that it does not lie in wait for a stray touch.
    var offers by remember { mutableIntStateOf(0) }
    LaunchedEffect(offers) {
        if (offers > 0) {
            delay(OFFER_MS)
            offers = 0
        }
    }
    val isOffering = offers > 0 && current.deed != PhoneDeed.STOPPED

    Box(Modifier.fillMaxWidth().padding(MARGIN), Alignment.Center) {
        Surface(
            modifier = Modifier
                .onGloballyPositioned { onPlaced(it.boundsInWindow()) }
                .graphicsLayer {
                    val scale = 0.5f + 0.5f * presence.value
                    scaleX = scale
                    scaleY = scale
                    translationY = (1f - presence.value) * -40.dp.toPx()
                    alpha = (presence.value * 4f).coerceIn(0f, 1f)
                    // Its shadow would be cut off in a layer of its own.
                    compositingStrategy = CompositingStrategy.ModulateAlpha
                },
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
            contentColor = MaterialTheme.colorScheme.onSurface,
            shadowElevation = 6.dp,
        ) {
            Row(
                modifier = Modifier
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClickLabel = "Offer to stop",
                    ) { offers++ }
                    .height(68.dp)
                    .padding(start = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                var eyes by remember { mutableStateOf(Offset.Zero) }
                ComputerEyes(
                    look = lookOf(current, eyes),
                    size = 58.dp,
                    modifier = Modifier.onGloballyPositioned {
                        eyes = it.positionOnScreen() + Offset(it.size.width / 2f, it.size.height / 2f)
                    },
                )
                Spacer(Modifier.width(12.dp))
                AnimatedContent(
                    targetState = if (isOffering) null else current.deed.word,
                    transitionSpec = {
                        (fadeIn(motion.defaultEffectsSpec()) + slideInVertically(motion.defaultSpatialSpec()) { it / 2 })
                            .togetherWith(
                                fadeOut(motion.fastEffectsSpec()) +
                                    slideOutVertically(motion.fastSpatialSpec()) { -it / 2 },
                            )
                            .using(SizeTransform(clip = false) { _, _ -> motion.defaultSpatialSpec() })
                    },
                    contentAlignment = Alignment.CenterStart,
                    label = "controlPillWord",
                ) { word ->
                    if (word == null) {
                        Button(
                            onClick = onStop,
                            shapes = ButtonDefaults.shapes(),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = MaterialTheme.colorScheme.errorContainer,
                                contentColor = MaterialTheme.colorScheme.onErrorContainer,
                            ),
                            modifier = Modifier.padding(end = 12.dp),
                        ) { Text("Stop") }
                    } else {
                        Text(
                            text = word,
                            style = MaterialTheme.typography.titleMediumEmphasized,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(end = 24.dp),
                        )
                    }
                }
            }
        }
    }
}

/** Where the [eyes] look for what the assistant does. */
@Composable
private fun lookOf(control: PhoneControl, eyes: Offset): Offset {
    var glance by remember { mutableIntStateOf(0) }
    LaunchedEffect(control.deed) {
        glance = 0
        while (control.deed == PhoneDeed.LOOKING) {
            delay(GLANCE_MS)
            glance = (glance + 1) % Glances.size
        }
    }
    val target = control.target
    if (target != null) {
        val way = Offset(target.x, target.y) - eyes
        val far = with(LocalDensity.current) { FAR.toPx() }
        return way / way.getDistance().coerceAtLeast(far)
    }
    return when (control.deed) {
        PhoneDeed.LOOKING -> Glances[glance]
        PhoneDeed.SCROLLING -> when (control.direction) {
            ScrollDirection.UP -> Offset(0f, -1f)
            ScrollDirection.LEFT -> Offset(-1f, 0f)
            ScrollDirection.RIGHT -> Offset(1f, 0f)
            ScrollDirection.DOWN, null -> Offset(0f, 1f)
        }

        PhoneDeed.NAVIGATING -> Offset(-1f, 0f)
        PhoneDeed.THINKING -> Offset(0.6f, -0.8f)
        PhoneDeed.TAPPING, PhoneDeed.TYPING, PhoneDeed.OPENING -> Offset(0f, 0.9f)
        PhoneDeed.WAITING, PhoneDeed.STOPPED -> Offset.Zero
    }
}

/** Over the screen below, as somebody who reads it. */
private val Glances = listOf(Offset(-0.7f, 0.5f), Offset(0.7f, 0.5f), Offset(-0.6f, 0.8f), Offset(0.6f, 0.8f))
private const val GLANCE_MS = 700L

/** From this distance on the eyes look to the side as far as they can. */
private val FAR = 160.dp

/** Around the pill in its window, for its shadow and its springs. */
internal val MARGIN = 16.dp
private const val OFFER_MS = 4_000L
