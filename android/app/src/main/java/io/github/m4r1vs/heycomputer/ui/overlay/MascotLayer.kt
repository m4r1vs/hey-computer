package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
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
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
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
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.components.Beat
import io.github.m4r1vs.heycomputer.ui.components.ComputerMascot
import io.github.m4r1vs.heycomputer.ui.components.MascotReadsAlong
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.Reactions
import io.github.m4r1vs.heycomputer.ui.components.TurnLook
import io.github.m4r1vs.heycomputer.ui.components.pause
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay

/**
 * Computer itself, at the upper edge of whatever is the topmost thing of the overlay. What listened in the orb
 * opens its eyes, comes along in the drop, and from then on looks over that edge.
 *
 * It belongs below the card and the input bar in the root, so that it is behind them, and takes no place from
 * them. A screen reader does not find it: the cards say all that it shows.
 */
@Composable
internal fun MascotLayer(
    state: OverlayUiState,
    mascot: MascotState,
    perch: MascotPerch,
    morph: EdgeMorphState,
    /** Whether it already had its eyes open in the orb. */
    wasAwake: Boolean,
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
    val current by rememberUpdatedState(state)
    val poked by rememberUpdatedState(onPoke)
    val cue = state.mascotCue(isWriting)

    // Only out of an orb that he saw, and not out of the picker, which has a way of its own to the card.
    val launchedAt = remember {
        morph.orbBounds?.center?.takeIf { morph.out > 0.45f && !morph.leftViaPicker }
    }
    val flown by remember { derivedStateOf { if (launchedAt == null) 1f else morph.flowed.within(0f, 0.9f) } }

    var seen by remember { mutableStateOf<OverlayUiState?>(null) }
    // When what it is about was another thing.
    var before by remember { mutableStateOf<OverlayUiState?>(null) }
    var isLeaving by remember { mutableStateOf(!staysFor(cue, before = null)) }
    LaunchedEffect(mascot) {
        if (launchedAt != null && !wasAwake) mascot.react(EyesOpen)
    }
    LaunchedEffect(mascot, state, notice) {
        val last = seen
        seen = state
        mascot.wake()
        val reaction = reactionTo(state, last) ?: return@LaunchedEffect
        when {
            reaction == MascotReaction.NUDGED -> mascot.nudge(reaction.beats)
            reaction.isBig -> mascot.cheer(reaction.beats)
            else -> mascot.react(reaction.beats)
        }
    }
    LaunchedEffect(mascot, cue, state::class) {
        val last = before
        before = current
        isLeaving = !staysFor(cue, last)
        if (cue.stance == Stance.LEAVING) {
            delay(GLANCE_MS)
            isLeaving = true
        }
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
            !isLeaving && !morph.isPickerMorphing && (launchedAt != null || morph.flowed >= 0.9f) &&
                (edge == null || hasRoomAbove(edge, statusBar, width))
        }
    }
    val rise = remember { Animatable(if (launchedAt != null) 1f else 0f) }
    LaunchedEffect(isWanted) { rise.animateTo(if (isWanted) 1f else 0f, motion.defaultSpatialSpec()) }
    val isShown by remember(statusBar, width) { derivedStateOf { isWanted || rise.value > 0.01f } }
    if (!isShown) return

    val sunk by animateFloatAsState(
        if (cue.stance == Stance.UP) 0f else 1f,
        motion.defaultSpatialSpec(),
        label = "mascotSunk",
    )
    val isMirrored = LocalLayoutDirection.current == LayoutDirection.Rtl

    Box(Modifier.fillMaxSize()) {
        val inset = with(LocalDensity.current) { INSET.toPx() }
        val middle: () -> Offset = remember(isMirrored, width, inset, screenWidth) {
            {
                val edge = perch.top
                val x = if (isMirrored) screenWidth - inset else inset
                val to = edge?.let { Offset(x, mascotMiddle(it, width, rise.value, sunk)) }
                val drop = if (launchedAt == null || flown == 1f) null else morph.blob
                when {
                    drop == null -> to ?: Offset(x, -width)
                    to == null -> drop.center
                    else -> inTheDrop(drop, to, width, isMirrored, flown)
                }
            }
        }
        LaunchedEffect(mascot, middle) {
            mascot.bounds = { Rect(middle() - Offset(width, width) / 2f, Size(width, width)) }
        }
        Looks(cue.looksAt, state, mascot, perch, caret, middle, screenWidth)

        ComputerMascot(
            state = mascot,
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
                    val scale = lerp(ORB_FACE / SIZE, 1f, flown)
                    scaleX = scale
                    scaleY = scale
                    alpha = if (launchedAt == null || wasAwake) 1f else morph.flowed.within(0f, 0.06f)
                }
                .drawWithContent {
                    // What is behind the edge stays hidden while the card is still half transparent. On its way
                    // there it is in front of the drop, as a whole, and so it is when the edge drops away below it.
                    val edge = maxOf(perch.edge ?: Float.MAX_VALUE, perch.top ?: Float.MAX_VALUE)
                    val below = edge + 2.dp.toPx() + size.height * (1f - flown.within(0.7f, 1f)) * 2f
                    val pad = size.width / 2
                    clipRect(-pad, -pad, size.width + pad, below - (middle().y - size.height / 2)) {
                        this@drawWithContent.drawContent()
                    }
                },
        )

        if (isWanted) {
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

/** Points its eyes to [at]. */
@Composable
private fun Looks(
    at: LooksAt,
    state: OverlayUiState,
    mascot: MascotState,
    perch: MascotPerch,
    caret: () -> Offset?,
    middle: () -> Offset,
    screenWidth: Float,
) {
    // The wave goes on below a question and next to the writing, and it is there again afterwards.
    val waveSince = remember(state::class) { System.nanoTime() }
    if (at == LooksAt.CARET) {
        // Only the input bar knows what is written next to a running turn, but it moves the caret.
        val text = (state as? OverlayUiState.Editing)?.draftText ?: caret().toString()
        MascotReadsAlong(mascot, text, isWriting = true, caret)
        return
    }
    val density = LocalDensity.current
    LaunchedEffect(mascot, at, middle, screenWidth) {
        when (at) {
            LooksAt.YOU, LooksAt.CARET -> mascot.attention = null

            LooksAt.TEXT -> {
                val aside = with(density) { Offset(40.dp.toPx(), 120.dp.toPx()) }
                mascot.attention = { middle() + aside }
            }

            LooksAt.WAVE -> {
                val wave = TurnLook.shared.wave
                val margin = with(density) { (WAVE_INSET + wave.radius.dp).toPx() }
                val depth = with(density) { WAVE_DEPTH.toPx() }
                var part by mutableFloatStateOf(waveAt(0L, wave.startMs, wave.crossingMs))
                mascot.attention = {
                    val y = (perch.edge ?: 0f) + depth
                    Offset(lerp(margin, screenWidth - margin, part), y)
                }
                // Without animations the shape stands still.
                if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) return@LaunchedEffect
                while (true) {
                    // As eyes do it, in small steps: the springs make one movement of them.
                    pause(WAVE_STEP_MS)
                    mascot.wake()
                    part = waveAt((System.nanoTime() - waveSince) / 1_000_000, wave.startMs, wave.crossingMs)
                }
            }
        }
    }
}

/** From the shape in the orb to a face. */
internal val EyesOpen = listOf(Beat(Mood.ASLEEP, 170), Beat(Mood.HAPPY, 420))

private val SIZE = 52.dp

/** From the side: where the rounded edge of the input bar is already straight. */
private val INSET = 68.dp
private val TOUCH_HEIGHT = 48.dp

/** How `Composer` shakes: in dp per second, and as late, as it is only then where it belongs. */
private const val SHAKE = 330f
private const val BAR_ARRIVAL_MS = 520L

/** For each dp to the side. */
private const val SWAY_DEGREES = 1.5f

private val WAVE_INSET = 28.dp
private val WAVE_DEPTH = 68.dp
private const val WAVE_STEP_MS = 120L

/** So long it looks at the answer. */
private const val GLANCE_MS = 1_300L
