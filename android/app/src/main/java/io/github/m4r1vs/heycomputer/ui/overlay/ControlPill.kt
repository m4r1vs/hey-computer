package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.control.PhoneControl
import io.github.m4r1vs.heycomputer.control.PhoneDeed
import io.github.m4r1vs.heycomputer.ui.components.ComputerEyes
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * Tells that the assistant controls the phone, and what it does. While it thinks, the pill draws itself
 * together into the shape behind its eyes, which then hangs on a thread from the camera. A tap offers to
 * stop. It leaves when [control] gets `null`, and calls [onGone] then. [onPlaced] gets where in the window
 * it can be touched.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun ControlPill(
    control: PhoneControl?,
    place: PillPlace,
    onStop: () -> Unit,
    onPlaced: (Rect) -> Unit,
    onGone: () -> Unit,
) {
    val spatial = MaterialTheme.motionScheme.slowSpatialSpec<Float>()
    val effects = MaterialTheme.motionScheme.fastEffectsSpec<Float>()
    var shown by remember { mutableStateOf(control) }
    if (control != null) shown = control
    val gone by rememberUpdatedState(onGone)
    val placed by rememberUpdatedState(onPlaced)
    val current = shown
    if (current == null) {
        LaunchedEffect(Unit) { gone() }
        return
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

    // Not at once: between actions that follow each other quickly it would only go to and fro.
    val isThinking = current.deed == PhoneDeed.THINKING && !isOffering
    var isHanging by remember { mutableStateOf(false) }
    LaunchedEffect(isThinking, control == null) {
        if (control == null) return@LaunchedEffect
        if (isThinking) delay(THOUGHT_MS)
        isHanging = isThinking
    }

    val motion = remember { PillMotion() }
    LaunchedEffect(isHanging) {
        if (isHanging) motion.open.animateTo(0f, PillMotion.DrawTogether) else motion.open.animateTo(1f, spatial)
    }
    LaunchedEffect(control == null) {
        when {
            control != null -> {
                motion.release.snapTo(0f)
                motion.presence.animateTo(1f, spatial)
            }

            isHanging -> {
                motion.presence.animateTo(0f, tween(PillMotion.REEL_IN_MS, easing = PillMotion.ReelIn))
                motion.release.animateTo(1f, tween(PillMotion.RELEASE_MS, easing = LinearEasing))
                gone()
            }

            else -> {
                motion.presence.animateTo(0f, effects)
                gone()
            }
        }
    }

    val density = LocalDensity.current
    var pillWidth by remember { mutableIntStateOf(0) }
    // The pill is in the middle, with the shape at its left end.
    val restX = { (place.width - pillWidth + place.density * PillPlace.PILL_HEIGHT) / 2 }
    LaunchedEffect(place) { motion.swing(place, restX) }
    LaunchedEffect(place, isHanging, pillWidth) {
        val left = (place.width - pillWidth) / 2
        val pill = Rect(left, place.pillTop, left + pillWidth, place.pillTop + place.density * PillPlace.PILL_HEIGHT)
        placed(if (isHanging) place.homeTouch else pill)
    }

    val thread = MaterialTheme.colorScheme.primary
    val rim = MaterialTheme.colorScheme.surface
    Box(Modifier.fillMaxWidth().height(with(density) { place.height.toDp() })) {
        Canvas(Modifier.matchParentSize()) { with(motion) { drawThread(place, restX(), thread, rim) } }
        Pill(
            control = current,
            isOffering = isOffering,
            motion = motion,
            onOffer = { offers++ },
            onStop = onStop,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .padding(top = with(density) { place.pillTop.toDp() })
                .onSizeChanged { pillWidth = it.width }
                .graphicsLayer {
                    transformOrigin = aroundEyes(size.width)
                    scaleX = motion.scale
                    scaleY = motion.scale
                    val rest = Offset((place.width - size.width + size.height) / 2, place.pillMiddle)
                    val way = motion.middle(place, rest.x) - rest
                    translationX = way.x
                    translationY = way.y
                    alpha = (motion.presence.value * 4f).coerceIn(0f, 1f)
                    // Its shadow would be cut off in a layer of its own.
                    compositingStrategy = CompositingStrategy.ModulateAlpha
                },
        )
        if (isHanging && control != null) {
            val touch = place.homeTouch
            Box(
                Modifier
                    .offset { IntOffset(touch.left.roundToInt(), touch.top.roundToInt()) }
                    .size(with(density) { touch.size.toDpSize() })
                    .offering { offers++ },
            )
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Pill(
    control: PhoneControl,
    isOffering: Boolean,
    motion: PillMotion,
    onOffer: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier,
) {
    val scheme = MaterialTheme.motionScheme
    Box(modifier.height(PillPlace.PILL_HEIGHT.dp).offering(onOffer)) {
        // It draws itself together behind the shape.
        Surface(
            modifier = Modifier.matchParentSize().graphicsLayer {
                transformOrigin = aroundEyes(size.width)
                val scale = lerp(1f, 0.6f, motion.hanging)
                scaleX = scale
                scaleY = scale
                alpha = if (motion.hanging < 1f) 1f else 0f
                compositingStrategy = CompositingStrategy.ModulateAlpha
            },
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
            shadowElevation = 6.dp,
            content = {},
        )
        Row(Modifier.fillMaxHeight().padding(start = 5.dp), verticalAlignment = Alignment.CenterVertically) {
            var eyes by remember { mutableStateOf(Offset.Zero) }
            ComputerEyes(
                look = lookOf(control, eyes),
                size = PillMotion.EYES.dp,
                asleep = { motion.hanging },
                awake = { motion.awake },
                modifier = Modifier.onGloballyPositioned {
                    eyes = it.positionOnScreen() + Offset(it.size.width / 2f, it.size.height / 2f)
                },
            )
            Box(
                Modifier
                    .fillMaxHeight()
                    .graphicsLayer {
                        alpha = ((motion.unrolled - 0.3f) / 0.6f).coerceIn(0f, 1f)
                        clip = motion.unrolled < 1f
                    }
                    .layout { measurable, constraints ->
                        val word = measurable.measure(constraints)
                        // What is left of it is the margin at the right of the eyes.
                        layout((word.width * motion.unrolled).roundToInt().coerceAtLeast(5.dp.roundToPx()), word.height) {
                            word.place(0, 0)
                        }
                    }
                    .padding(start = 12.dp),
                Alignment.CenterStart,
            ) {
                AnimatedContent(
                    targetState = if (isOffering) null else control.deed.word,
                    transitionSpec = {
                        (fadeIn(scheme.defaultEffectsSpec()) + slideInVertically(scheme.defaultSpatialSpec()) { it / 2 })
                            .togetherWith(
                                fadeOut(scheme.fastEffectsSpec()) +
                                    slideOutVertically(scheme.fastSpatialSpec()) { -it / 2 },
                            )
                            .using(SizeTransform(clip = false) { _, _ -> scheme.defaultSpatialSpec() })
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
                            color = MaterialTheme.colorScheme.onSurface,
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

/** The eyes are at the left end, in a square as high as the pill. */
private fun GraphicsLayerScope.aroundEyes(width: Float) = TransformOrigin(if (width > 0) size.height / 2 / width else 0.5f, 0.5f)

@Composable
private fun Modifier.offering(onOffer: () -> Unit) = clickable(
    interactionSource = remember { MutableInteractionSource() },
    indication = null,
    onClickLabel = "Offer to stop",
    onClick = onOffer,
)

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

/** How long it says that it thinks before it hangs itself up. */
private const val THOUGHT_MS = 500L
private const val OFFER_MS = 4_000L
