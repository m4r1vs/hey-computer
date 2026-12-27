package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.compose.ui.zIndex
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.components.ComputerMascot
import io.github.m4r1vs.heycomputer.ui.components.MascotReadsAlong
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.Reactions
import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import io.github.m4r1vs.heycomputer.ui.components.WaveSwimmer
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * Computer itself, at the upper edge of whatever is the topmost thing of the overlay. What listened in the orb
 * comes along in the drop, and from then on looks over that edge. When there is something to do, it leaps into the
 * thinking wave and is the shape on it, until the answer is there and it leaps back.
 *
 * It belongs below the card and the input bar in the root, so that it is behind them, except for a leap, and takes
 * no place from them. A screen reader does not find it: the cards say all that it shows.
 */
@Composable
internal fun MascotLayer(
    state: OverlayUiState,
    mascot: MascotState,
    perch: MascotPerch,
    morph: EdgeMorphState,
    swimmer: WaveSwimmer,
    /** Whether the input bar is there, and what it shakes its head about. */
    hasInput: Boolean,
    notice: String?,
    screenWidth: Float,
    /** Whether the input bar has the focus. */
    isWriting: Boolean,
    /** Null while there is no field to write in. */
    caret: () -> Offset?,
    onPoke: () -> Unit,
) {
    val motion = MaterialTheme.motionScheme
    val poked by rememberUpdatedState(onPoke)
    val current by rememberUpdatedState(state)
    val cue = state.mascotCue(isWriting)

    // Only out of an orb that he saw, and not out of the picker, which has a way of its own to the card.
    val launchedAt = remember {
        morph.orbBounds?.center?.takeIf { morph.out > 0.45f && !morph.leftViaPicker }
    }
    val flown by remember { derivedStateOf { if (launchedAt == null) 1f else morph.flowed.within(0f, 0.9f) } }

    var seen by remember { mutableStateOf<OverlayUiState?>(null) }
    // When what it is about was another thing.
    var before by remember { mutableStateOf<OverlayUiState?>(null) }
    var isAway by remember { mutableStateOf(!state.hasMascot(before = null)) }
    LaunchedEffect(mascot) {
        // The orb may have been gone before they were open.
        if (!swimmer.isIn) mascot.eyes.animateTo(1f, spring(dampingRatio = 0.6f, stiffness = 170f))
    }

    // 0 at the edge and 1 in the wave. A turn that was not begun here has its shape there already.
    val dive = remember { Animatable(if (state.isInTheWave && launchedAt == null) 1f else 0f) }
    remember { swimmer.isIn = dive.value == 1f }
    val stretch = remember { Animatable(0f) }
    var landing by remember { mutableStateOf<MascotReaction?>(null) }
    LaunchedEffect(mascot, state, notice) {
        val last = seen
        seen = state
        mascot.wake()
        val reaction = reactionTo(state, last)
        when {
            reaction == MascotReaction.NUDGED -> swimmer.splash()
            dive.value > 0f -> landing = reaction
            reaction != null -> mascot.take(reaction)
        }
    }
    LaunchedEffect(mascot, state::class) {
        isAway = !state.hasMascot(before)
        before = state
    }

    val sway = remember { Animatable(0f) }
    var hasArrived by remember(hasInput) { mutableStateOf(false) }
    LaunchedEffect(hasInput) {
        delay(BAR_ARRIVAL_MS)
        hasArrived = true
    }
    LaunchedEffect(mascot, notice, hasArrived) {
        if (notice == null || !hasArrived) return@LaunchedEffect
        mascot.react(Reactions.Rattled)
        // The spring of the bar in `ComposerMotion.shakeHead`, so that both go to the same side.
        sway.animateTo(0f, spring(dampingRatio = 0.3f, stiffness = 900f, visibilityThreshold = 0.1f), SHAKE)
    }

    val width = with(LocalDensity.current) { SIZE.toPx() }
    val statusBar = WindowInsets.statusBars.getTop(LocalDensity.current).toFloat()
    val isWanted by remember(statusBar, width) {
        derivedStateOf {
            val edge = perch.edge
            !isAway && !morph.isPickerMorphing && (launchedAt != null || morph.flowed >= 0.9f) &&
                (edge == null || hasRoomAbove(edge, statusBar, width))
        }
    }
    val rise = remember { Animatable(if (launchedAt != null) 1f else 0f) }
    LaunchedEffect(isWanted) { rise.animateTo(if (isWanted) 1f else 0f, motion.defaultSpatialSpec()) }
    val shapeSize = with(LocalDensity.current) { TurnLook.shared.wave.radius.dp.toPx() } * 2 / (width * MascotFit.BODY)
    val clear = with(LocalDensity.current) { CLEAR.toPx() }
    // Where it left the wave, which goes away then.
    var cameFrom by remember { mutableStateOf<Offset?>(null) }
    LaunchedEffect(mascot, state.isInTheWave) {
        if (state.isInTheWave) {
            if (dive.value == 1f) return@LaunchedEffect
            cameFrom = null
            // Not out of the middle of the drop, and not before there is water.
            snapshotFlow { flown > LEAVES_DROP_AT && swimmer.water != null }.first { it }
            if (dive.value == 0f) stretch.animateTo(-1f, tween(CROUCH_MS))
            launch { stretch.animateTo(0f, spring(dampingRatio = 0.45f, stiffness = 260f), 9f) }
            launch {
                delay(EYES_CLOSE_AFTER_MS)
                mascot.eyes.animateTo(0f, tween(EYES_CLOSE_MS))
            }
            dive.animateTo(1f, tween((LEAP_MS * (1f - dive.value)).toInt(), easing = LinearEasing))
            swimmer.isIn = true
            swimmer.splash()
        } else {
            if (dive.value == 0f) {
                // It may have been about to leap.
                stretch.animateTo(0f, motion.fastSpatialSpec())
                return@LaunchedEffect
            }
            cameFrom = swimmer.center ?: return@LaunchedEffect dive.snapTo(0f)
            if (dive.value == 1f) mascot.eyes.snapTo(0f)
            swimmer.isIn = false
            launch { mascot.eyes.animateTo(1f, spring(dampingRatio = 0.5f, stiffness = 170f)) }
            launch { stretch.animateTo(0f, spring(dampingRatio = 0.45f, stiffness = 260f), 9f) }
            dive.animateTo(0f, tween((LEAP_MS * dive.value).toInt(), easing = LinearEasing))
            launch { stretch.animateTo(0f, spring(dampingRatio = 0.4f, stiffness = 300f), -9f) }
            landing?.let(mascot::take)
            landing = null
        }
    }
    val isShown by remember(statusBar, width) {
        derivedStateOf { !(swimmer.isIn && dive.value == 1f) && (isWanted || rise.value > 0.01f || dive.value > 0f) }
    }
    if (!isShown) return

    val isMirrored = LocalLayoutDirection.current == LayoutDirection.Rtl

    // In front of the card from the moment it gets ready, or that would come up over it.
    val isLeaping by remember { derivedStateOf { dive.value > 0f || current.isInTheWave } }
    Box(Modifier.fillMaxSize().zIndex(if (isLeaping) 1f else 0f)) {
        val inset = with(LocalDensity.current) { MASCOT_INSET.toPx() }
        val perched: () -> Offset = remember(isMirrored, width, inset, screenWidth) {
            {
                val edge = perch.top
                val x = if (isMirrored) screenWidth - inset else inset
                val to = edge?.let { Offset(x, mascotMiddle(it, width, rise.value)) }
                val drop = if (launchedAt == null || flown == 1f) null else morph.blob
                when {
                    drop == null -> to ?: Offset(x, -width)
                    to == null -> drop.center
                    else -> inTheDrop(drop, to, width, isMirrored, flown)
                }
            }
        }
        val leap: () -> Leap? = remember(perched, width, clear) {
            {
                if (dive.value == 0f) {
                    null
                } else {
                    val wave = cameFrom ?: swimmer.center
                    // So high that all of it is above the edge when it changes to the other side of it.
                    wave?.let { Leap(perched(), it, width * MascotFit.AWAY + clear) }
                }
            }
        }
        val middle: () -> Offset = remember(perched, leap) { { leap()?.at(dive.value) ?: perched() } }
        LaunchedEffect(mascot, middle) {
            mascot.bounds = { Rect(middle() - Offset(width, width) / 2f, Size(width, width)) }
        }
        Looks(cue.looksAt, state, mascot, caret, middle)

        ComputerMascot(
            state = mascot,
            tint = MaterialTheme.colorScheme.primary,
            tinted = { dive.value.within(0.35f, 0.95f) },
            modifier = Modifier
                .size(SIZE)
                .graphicsLayer {
                    val at = middle()
                    translationX = at.x - size.width / 2 + sway.value.dp.toPx()
                    // It is only held at its lower end.
                    rotationZ = sway.value * SWAY_DEGREES
                    transformOrigin = TransformOrigin(0.5f, 1f)
                    translationY = at.y - size.height / 2
                    // As large as the shape in the orb at first, which it takes the place of.
                    val scale = lerp(ORB_FACE / SIZE, 1f, flown) * lerp(1f, shapeSize, smoothStep(dive.value))
                    // Down before it leaps, and long while it is fast.
                    val long = stretch.value * STRETCH
                    scaleX = scale * (1f - long * 0.7f)
                    scaleY = scale * (1f + long)
                }
                .drawWithContent {
                    // What is behind the edge stays hidden while the card is still half transparent. On its way
                    // there it is in front of the drop, as a whole, and so it is when the edge drops away below it.
                    val edge = maxOf(perch.edge ?: Float.MAX_VALUE, perch.top ?: Float.MAX_VALUE)
                    val below = edge + 2.dp.toPx() + size.height * (1f - flown.within(0.7f, 1f)) * 2f
                    val pad = size.width / 2
                    // From its highest point on it is in front.
                    val leaping = leap()
                    if (leaping != null && dive.value > leaping.turnsAt) return@drawWithContent drawContent()
                    clipRect(-pad, -pad, size.width + pad, below - (middle().y - size.height / 2)) {
                        this@drawWithContent.drawContent()
                    }
                },
        )

        if (isWanted && !isLeaping) {
            Box(
                Modifier
                    .size(SIZE, TOUCH_HEIGHT)
                    .graphicsLayer {
                        translationX = middle().x - size.width / 2
                        translationY = (perch.top ?: 0f) - size.height
                    }
                    // A tap beside the card closes the overlay, but not one on its inhabitant.
                    .pointerInput(mascot) {
                        detectTapGestures(
                            onPress = { at ->
                                val origin = Offset(middle().x - size.width / 2, (perch.top ?: 0f) - size.height)
                                mascot.touch(origin + at, isOnIt = true)
                                poked()
                                tryAwaitRelease()
                                mascot.release()
                            },
                        )
                    },
            )
        }
    }
}

private fun MascotState.take(reaction: MascotReaction) =
    if (reaction.isBig) cheer(reaction.beats) else react(reaction.beats)

/** Points its eyes to [at]. */
@Composable
private fun Looks(
    at: LooksAt,
    state: OverlayUiState,
    mascot: MascotState,
    caret: () -> Offset?,
    middle: () -> Offset,
) {
    if (at == LooksAt.CARET) {
        // Only the input bar knows what is written below an answer, but it moves the caret.
        val text = (state as? OverlayUiState.Editing)?.draftText ?: caret().toString()
        MascotReadsAlong(mascot, text, isWriting = true, caret)
        return
    }
    val aside = with(LocalDensity.current) { Offset(40.dp.toPx(), 120.dp.toPx()) }
    LaunchedEffect(mascot, at, middle) {
        mascot.attention = if (at == LooksAt.TEXT) ({ middle() + aside }) else null
    }
}

private val SIZE = 52.dp

/** From the side: where the rounded edge of the input bar is already straight. */
internal val MASCOT_INSET = 68.dp
private val TOUCH_HEIGHT = 48.dp

/** How `Composer` shakes: in dp per second, and as late, as it is only then where it belongs. */
private const val SHAKE = 330f
private const val BAR_ARRIVAL_MS = 520L

/** For each dp to the side. */
private const val SWAY_DEGREES = 1.5f

/** How much longer it gets when it leaps, for each unit of its spring. */
private const val STRETCH = 0.16f

/** Between it and the edge at the highest point of a leap. */
private val CLEAR = 14.dp
private const val LEAP_MS = 640
private const val CROUCH_MS = 130
private const val EYES_CLOSE_AFTER_MS = 330L
private const val EYES_CLOSE_MS = 170

/** The drop has got to its edge with it then. */
private const val LEAVES_DROP_AT = 0.9f
