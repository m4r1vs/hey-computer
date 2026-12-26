package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.spring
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
import androidx.compose.runtime.derivedStateOf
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
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * Tells that the assistant controls the phone, and what it does. While it thinks, the pill draws itself
 * together into the shape behind its eyes, which then hangs on a thread from the camera. A tap offers to
 * stop. It leaves when [control] gets `null`, and calls [onGone] then. [onPlaced] gets where in the window
 * it can be touched. [onReturned] is the moment in which the phone is its owner's again.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ControlPill(
    control: PhoneControl?,
    place: PillPlace,
    motion: PillMotion,
    toolAt: () -> Offset?,
    onStop: () -> Unit,
    onPlaced: (Rect) -> Unit,
    onReturned: () -> Unit,
    onGone: () -> Unit,
) {
    val spatial = MaterialTheme.motionScheme.slowSpatialSpec<Float>()
    val aside = MaterialTheme.motionScheme.defaultSpatialSpec<Float>()
    var shown by remember { mutableStateOf(control) }
    if (control != null) shown = control
    val gone by rememberUpdatedState(onGone)
    val placed by rememberUpdatedState(onPlaced)
    val returned by rememberUpdatedState(onReturned)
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

    LaunchedEffect(isHanging) {
        if (isHanging) motion.open.animateTo(0f, PillMotion.DrawTogether) else motion.open.animateTo(1f, spatial)
    }
    // It stays there while it thinks about it, and comes back when it hangs or when the next action is elsewhere.
    var isAside by remember { mutableStateOf(false) }
    LaunchedEffect(current.step, isHanging) {
        when {
            isHanging -> isAside = false
            current.deed !in setOf(PhoneDeed.THINKING, PhoneDeed.WAITING, PhoneDeed.STOPPED) ->
                isAside = listOfNotNull(current.target, current.end).any { place.isUnderPill(Offset(it.x, it.y)) }
        }
    }
    LaunchedEffect(isAside) { motion.aside.animateTo(if (isAside) 1f else 0f, aside) }
    LaunchedEffect(control == null) {
        when {
            control != null -> {
                motion.release.snapTo(0f)
                motion.drop.snapTo(0f)
                motion.presence.animateTo(1f, spatial)
            }

            else -> {
                if (current.deed == PhoneDeed.STOPPED) {
                    motion.drop.animateTo(1f, tween(PillMotion.DROP_MS, easing = FallEasing))
                    motion.presence.snapTo(0f)
                } else {
                    motion.presence.animateTo(0f, tween(PillMotion.REEL_IN_MS, easing = PillMotion.ReelIn))
                }
                returned()
                motion.release.animateTo(1f, tween(PillMotion.RELEASE_MS, easing = LinearEasing))
                gone()
            }
        }
    }
    LaunchedEffect(current.deed == PhoneDeed.WAITING) {
        while (current.deed == PhoneDeed.WAITING) {
            motion.hop.animateTo(1f, tween(170, easing = LinearOutSlowInEasing))
            motion.hop.animateTo(0f, spring(dampingRatio = 0.4f, stiffness = 500f))
            delay(HOP_MS)
        }
        motion.hop.animateTo(0f)
    }

    val density = LocalDensity.current
    val pillWidth = motion.pillWidth
    LaunchedEffect(place) { motion.swing(place) { motion.restX(place) } }
    LaunchedEffect(place, isHanging, isAside, pillWidth) {
        val left = (place.width - pillWidth) / 2
        val top = place.pillTop + if (isAside) place.density * PillPlace.ASIDE else 0f
        val pill = Rect(left, top, left + pillWidth, top + place.density * PillPlace.PILL_HEIGHT)
        placed(if (isHanging) place.homeTouch else pill)
    }

    val thread = MaterialTheme.colorScheme.primary
    val rim = MaterialTheme.colorScheme.surface
    Box(Modifier.fillMaxWidth().height(with(density) { place.height.toDp() })) {
        Canvas(Modifier.matchParentSize()) { with(motion) { drawThread(place, motion.restX(place), thread, rim) } }
        Pill(
            control = current,
            isOffering = isOffering,
            motion = motion,
            toolAt = toolAt,
            onOffer = { offers++ },
            onStop = onStop,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .padding(top = with(density) { place.pillTop.toDp() })
                .onSizeChanged { motion.pillWidth = it.width }
                .graphicsLayer {
                    transformOrigin = aroundEyes(size.width)
                    scaleX = motion.scale
                    scaleY = motion.scale
                    val rest = Offset((place.width - size.width + size.height) / 2, place.pillMiddle)
                    val way = motion.middle(place, rest.x) - rest
                    translationX = way.x
                    val fallen = motion.drop.value
                    translationY = way.y + fallen * 40.dp.toPx()
                    rotationZ = fallen * 9f
                    alpha = (motion.presence.value * 4f).coerceIn(0f, 1f) * (1f - fallen)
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
    toolAt: () -> Offset?,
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
                look = lookOf(control, eyes, toolAt),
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

/** Where the [eyes] look: at the tool as long as there is one. */
@Composable
private fun lookOf(control: PhoneControl, eyes: Offset, toolAt: () -> Offset?): Offset {
    val far = with(LocalDensity.current) { FAR.toPx() }
    val atTool by remember(eyes, far) {
        derivedStateOf {
            toolAt()?.let { tool ->
                val way = tool - eyes
                val look = way / way.getDistance().coerceAtLeast(far)
                // Not for every pixel, because each new look composes the eyes again.
                Offset((look.x * LOOKS).roundToInt() / LOOKS, (look.y * LOOKS).roundToInt() / LOOKS)
            }
        }
    }
    return atTool ?: when (control.deed) {
        PhoneDeed.THINKING -> Offset(0.6f, -0.8f)
        PhoneDeed.WAITING, PhoneDeed.STOPPED -> Offset.Zero
        PhoneDeed.LOOKING, PhoneDeed.SCROLLING, PhoneDeed.TAPPING, PhoneDeed.TYPING, PhoneDeed.OPENING,
        PhoneDeed.NAVIGATING,
        -> Offset(0f, 0.9f)
    }
}

private const val LOOKS = 12f
private const val HOP_MS = 1_500L
private val FallEasing = CubicBezierEasing(0.5f, -0.3f, 0.9f, 0.6f)

/** From this distance on the eyes look to the side as far as they can. */
private val FAR = 160.dp

/** How long it says that it thinks before it hangs itself up. */
private const val THOUGHT_MS = 500L
private const val OFFER_MS = 4_000L
