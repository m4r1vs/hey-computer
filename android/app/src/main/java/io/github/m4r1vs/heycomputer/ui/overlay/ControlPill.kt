package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.CubicBezierEasing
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
import androidx.compose.foundation.layout.padding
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
import androidx.compose.runtime.mutableFloatStateOf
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
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionOnScreen
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.control.PhoneControl
import io.github.m4r1vs.heycomputer.control.PhoneDeed
import io.github.m4r1vs.heycomputer.ui.components.ComputerEyes
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * Always-full status pill telling the owner that the assistant controls the phone and what it is
 * doing. The [ComputerEyes] mascot anchors the action thread in [ThreadTool]. A tap offers a red
 * Stop button for 4 seconds. Leaves when [control] becomes `null`, calling [onReturned] and
 * [onGone].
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
    val asideSpec = MaterialTheme.motionScheme.defaultSpatialSpec<Float>()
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

    // Reverts to the deed word on its own so a stray touch does not stop the turn later.
    var offers by remember { mutableIntStateOf(0) }
    LaunchedEffect(offers) {
        if (offers > 0) {
            delay(OFFER_MS)
            offers = 0
        }
    }
    val isOffering = offers > 0 && current.deed != PhoneDeed.STOPPED

    // Dynamically dodge below top-screen targets so the pill never obscures them while the string
    // arcs upward from the mascot to the target.
    var asideTarget by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(current.step, place) {
        asideTarget = when (current.deed) {
            PhoneDeed.THINKING, PhoneDeed.LOOKING, PhoneDeed.STOPPED -> 0f
            else -> {
                val spots = buildList {
                    current.target?.let { add(Offset(it.x, it.y)) }
                    current.end?.let { add(Offset(it.x, it.y)) }
                    current.path?.forEach { add(Offset(it.x, it.y)) }
                    current.secondaryPath?.forEach { add(Offset(it.x, it.y)) }
                }
                place.asideOffsetFor(spots)
            }
        }
    }
    LaunchedEffect(asideTarget) { motion.aside.animateTo(asideTarget, asideSpec) }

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
                    motion.presence.animateTo(0f, tween(PillMotion.LEAVE_MS, easing = LinearEasing))
                }
                returned()
                motion.release.animateTo(1f, tween(PillMotion.RELEASE_MS, easing = LinearEasing))
                gone()
            }
        }
    }

    val density = LocalDensity.current
    val pillWidth = motion.pillWidth
    LaunchedEffect(place, asideTarget, pillWidth) {
        val left = (place.width - pillWidth) / 2f
        val top = place.pillTop + asideTarget
        placed(Rect(left, top, left + pillWidth, top + place.density * PillPlace.PILL_HEIGHT))
    }

    val thread = MaterialTheme.colorScheme.primary
    val rim = MaterialTheme.colorScheme.surface
    Box(Modifier.fillMaxWidth().height(with(density) { place.height.toDp() })) {
        Canvas(Modifier.matchParentSize()) { with(motion) { drawRelease(place, thread, rim) } }
        Pill(
            control = current,
            isOffering = isOffering,
            toolAt = toolAt,
            onOffer = { offers++ },
            onStop = onStop,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .padding(top = with(density) { place.pillTop.toDp() })
                .onSizeChanged { motion.pillWidth = it.width }
                .graphicsLayer {
                    val presence = motion.presence.value.coerceIn(0f, 1.15f)
                    val fallen = motion.drop.value
                    transformOrigin = TransformOrigin(0.5f, 0.5f)
                    val scale = lerp(0.84f, 1f, presence)
                    scaleX = scale
                    scaleY = scale
                    translationY = motion.aside.value +
                        fallen * PillMotion.DROP_OFFSET_DP.dp.toPx() -
                        (1f - presence.coerceAtMost(1f)) * PillMotion.ENTER_OFFSET_DP.dp.toPx()
                    rotationZ = fallen * 9f
                    alpha = presence.coerceIn(0f, 1f) * (1f - fallen)
                    // Keep shadow crisp without offscreen clipping.
                    compositingStrategy = CompositingStrategy.ModulateAlpha
                },
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Pill(
    control: PhoneControl,
    isOffering: Boolean,
    toolAt: () -> Offset?,
    onOffer: () -> Unit,
    onStop: () -> Unit,
    modifier: Modifier,
) {
    val scheme = MaterialTheme.motionScheme
    Box(modifier.height(PillPlace.PILL_HEIGHT.dp).offering(onOffer)) {
        Surface(
            modifier = Modifier.matchParentSize(),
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
                modifier = Modifier.onGloballyPositioned {
                    eyes = it.positionOnScreen() + Offset(it.size.width / 2f, it.size.height / 2f)
                },
            )
            Box(
                Modifier
                    .fillMaxHeight()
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

@Composable
private fun Modifier.offering(onOffer: () -> Unit) = clickable(
    interactionSource = remember { MutableInteractionSource() },
    indication = null,
    onClickLabel = "Offer to stop",
    onClick = onOffer,
)

/**
 * Where the [eyes] look: tracks the active tool when one is out, scans organically across the
 * screen while [PhoneDeed.LOOKING] (no thread or lens), and glances thoughtfully up-right while
 * [PhoneDeed.THINKING].
 */
@Composable
private fun lookOf(control: PhoneControl, eyes: Offset, toolAt: () -> Offset?): Offset {
    val far = with(LocalDensity.current) { FAR.toPx() }
    val atTool by remember(eyes, far) {
        derivedStateOf {
            toolAt()?.let { tool ->
                val way = tool - eyes
                val look = way / way.getDistance().coerceAtLeast(far)
                // Quantize slightly so every pixel of spring motion does not recompose the eyes.
                Offset((look.x * LOOKS).roundToInt() / LOOKS, (look.y * LOOKS).roundToInt() / LOOKS)
            }
        }
    }

    var scanIndex by remember { mutableIntStateOf(0) }
    LaunchedEffect(control.deed == PhoneDeed.LOOKING) {
        if (control.deed != PhoneDeed.LOOKING) return@LaunchedEffect
        scanIndex = 0
        while (true) {
            delay(SCAN_STEP_MS)
            scanIndex = (scanIndex + 1) % LOOKING_SCAN_GAZES.size
        }
    }

    if (control.deed == PhoneDeed.LOOKING) {
        return LOOKING_SCAN_GAZES[scanIndex]
    }
    return atTool ?: when (control.deed) {
        PhoneDeed.THINKING -> Offset(0.6f, -0.8f)
        PhoneDeed.STOPPED -> Offset.Zero
        PhoneDeed.LOOKING -> LOOKING_SCAN_GAZES[scanIndex]
        PhoneDeed.SCROLLING, PhoneDeed.DRAGGING, PhoneDeed.ZOOMING, PhoneDeed.TAPPING,
        PhoneDeed.TYPING, PhoneDeed.OPENING, PhoneDeed.NAVIGATING,
        -> Offset(0f, 0.9f)
    }
}

private const val LOOKS = 12f
private const val SCAN_STEP_MS = 420L
private val LOOKING_SCAN_GAZES = listOf(
    Offset(-0.78f, 0.35f),
    Offset(0.78f, 0.35f),
    Offset(-0.55f, 0.85f),
    Offset(0.65f, 0.78f),
    Offset(0f, 0.65f),
)
private val FallEasing = CubicBezierEasing(0.5f, -0.3f, 0.9f, 0.6f)

/** From this distance on the eyes look to the side as far as they can. */
private val FAR = 160.dp
private const val OFFER_MS = 4_000L
