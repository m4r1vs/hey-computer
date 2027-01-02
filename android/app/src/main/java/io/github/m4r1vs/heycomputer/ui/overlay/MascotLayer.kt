package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.compose.ui.zIndex
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.composer.BarFace
import io.github.m4r1vs.heycomputer.ui.composer.BarWave
import io.github.m4r1vs.heycomputer.ui.composer.Carried
import io.github.m4r1vs.heycomputer.ui.composer.FACE
import io.github.m4r1vs.heycomputer.ui.composer.Waves
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import kotlinx.coroutines.delay

/**
 * Computer itself, behind the input bar as in the app. What listened in the orb comes along in the drop, and from then
 * on looks over the upper edge of the bar. A card that has no input bar below it is what it looks over instead.
 *
 * It belongs above the cards and the input bar, which its edge and the water of the bar cut off from it.
 */
@Composable
internal fun MascotLayer(
    state: OverlayUiState,
    wave: BarWave,
    morph: EdgeMorphState,
    /** Whether the input bar is there, and what it shakes its head about. */
    hasInput: Boolean,
    notice: String?,
    /** Whether the input bar has the focus. */
    isWriting: Boolean,
    haptics: HapticsPlayer,
    onPoke: () -> Unit,
) {
    // Only out of an orb that was seen, and not out of the picker, which has a way of its own to the card.
    val launchedAt = remember {
        morph.orbBounds?.center?.takeIf { morph.out > 0.45f && !morph.leftViaPicker }
    }
    val flown by remember { derivedStateOf { if (launchedAt == null) 1f else morph.flowed.within(0f, 0.9f) } }
    LaunchedEffect(wave) {
        // The orb may have been gone before they were open.
        wave.mascot.eyes.animateTo(1f, spring(dampingRatio = 0.6f, stiffness = 170f))
    }

    val hasLanded by remember { derivedStateOf { flown == 1f } }
    val streaming = state as? OverlayUiState.Streaming
    if (hasLanded) {
        // Another request in the middle of one moves the water as well.
        Waves(wave, state.waveState(isWriting), step = streaming?.progressStatus?.let { it to streaming.promptText }, haptics)
    }
    LaunchedEffect(wave, state::class) {
        wave.mascot.wake()
        if (state is OverlayUiState.LocalActionConfirmed && !state.isError) wave.mascot.cheer()
    }

    val sway = remember { Animatable(0f) }
    var hasArrived by remember(hasInput) { mutableStateOf(false) }
    LaunchedEffect(hasInput) {
        delay(BAR_ARRIVAL_MS)
        hasArrived = true
    }
    LaunchedEffect(wave, notice, hasArrived) {
        if (notice == null || !hasArrived) return@LaunchedEffect
        // The spring of the bar in `ComposerMotion.shakeHead`, so that both go to the same side.
        sway.animateTo(0f, spring(dampingRatio = 0.3f, stiffness = 900f, visibilityThreshold = 0.1f), SHAKE)
    }

    val density = LocalDensity.current.density
    val size = FACE.value * density
    val isWanted by remember {
        derivedStateOf { !morph.isPickerMorphing && (launchedAt != null || morph.flowed >= 0.9f) }
    }
    // With an input bar or without, it comes up anew.
    val rise = remember(hasInput) { Animatable(if (launchedAt != null && !hasLanded) 1f else 0f) }
    val spec = MaterialTheme.motionScheme.defaultSpatialSpec<Float>()
    LaunchedEffect(rise, isWanted) { rise.animateTo(if (isWanted) 1f else 0f, spec) }

    BarFace(
        wave = wave,
        modifier = Modifier.fillMaxSize().zIndex(1f),
        origin = { wave.corner },
        carried = { seat ->
            val drop = morph.blob?.takeIf { flown < 1f }
            when {
                drop != null -> Carried(
                    at = inTheDrop(drop, seat, size, flown),
                    // As large as the shape in the orb at first, which it takes the place of.
                    scale = lerp(ORB_FACE / FACE, 1f, flown),
                    // It is in front of the drop, as a whole, and then behind the edge of the bar.
                    below = wave.corner.y + size * (1f - flown.within(0.7f, 1f)) * 2f,
                )
                rise.value != 1f && wave.isSeated -> Carried(
                    at = seat + Offset(0f, size * (UP + AWAY) * (1f - rise.value)),
                    scale = 1f,
                    below = wave.corner.y,
                )
                else -> null
            }
        },
        sway = { sway.value },
        onPoke = onPoke,
    )
}

/** From the side of the screen to the bar. */
internal val OVERLAY_SIDE = 12.dp

/** How `Composer` shakes: in dp per second, and as late, as it is only then where it belongs. */
private const val SHAKE = 330f
private const val BAR_ARRIVAL_MS = 520L

/** Parts of its size: from its middle down to the edge when it looks over that, and up to it when nothing is left above. */
private const val UP = 0.27f
private const val AWAY = 0.62f

/**
 * Where its middle is on the way: in the [drop] at first, then over to the place it will be [to], as far as the drop
 * already reaches. So it is carried, and never falls out.
 */
internal fun inTheDrop(drop: Rect, to: Offset, size: Float, flown: Float): Offset {
    val carried = Offset(drop.left + minOf(size, drop.width / 2), drop.top + minOf(size, drop.height) / 2)
    val at = lerp(carried, to, smoothStep(flown.within(0.5f, 1f)))
    return at.copy(x = at.x.coerceAtLeast(drop.left + minOf(size, drop.width) / 2))
}
