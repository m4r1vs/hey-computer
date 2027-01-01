package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.progressSemantics
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.assistant.PickerConversation
import io.github.m4r1vs.heycomputer.ui.components.Beat
import io.github.m4r1vs.heycomputer.ui.components.ComputerMascot
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.rememberBeatClock
import io.github.m4r1vs.heycomputer.ui.composer.PILL_HEIGHT
import io.github.m4r1vs.heycomputer.ui.theme.needsYou
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * How the assistant comes on screen: a drop runs out of the edge at the side key, tears off and floats
 * beside it. Later it flows into the place of the card and the input bar, or blooms leftward into the
 * floating conversation picker.
 */
@Stable
internal class EdgeMorphState {
    /** Where it flows to, which moves along with the keyboard. */
    var target by mutableStateOf<Rect?>(null)

    /** Exact bounds of the destination conversation card (excluding composer), for picker morph. */
    var cardTarget by mutableStateOf<Rect?>(null)

    /** Live bounds of the whole picker, used as origin for flick wash. */
    var pickerBounds: Rect? = null

    /** Live bounds of its cards by their index. The chosen one becomes the card of the conversation. */
    val pickerCards = HashMap<Int, Rect>()

    /** Frozen bounds of the card of the conversation that was selected. */
    var pickerOriginRect by mutableStateOf<Rect?>(null)

    /** Index of the conversation selected from the picker, kept vivid longer during the morph. */
    var selectedPickerIndex by mutableIntStateOf(-1)

    /** Live bounds of the resting orb, used as fallback origin for quick-flick wash. */
    var orbBounds: Rect? = null

    /** Vertical resting center of the orb in root pixels, for velocity normalization. */
    var orbRestCenterY: Float = 0f

    // Gesture & picker state owned here so release/launch never snaps back between pointer and flight.
    var isTouching by mutableStateOf(false)
    var dragOffsetX by mutableFloatStateOf(0f)
    var dragOffsetY by mutableFloatStateOf(0f)
    var downProgress by mutableFloatStateOf(0f)
    var downCommitted by mutableStateOf(false)
    var leftProgress by mutableFloatStateOf(0f)
    var rightCommitted by mutableStateOf(false)
    var pickerEngaged by mutableStateOf(false)
    var pickerTarget by mutableStateOf<PickerTarget>(PickerTarget.None)
    var inCancelZone by mutableStateOf(false)
    var cancelProgress by mutableFloatStateOf(0f)
    var scrubOffsetY by mutableFloatStateOf(0f)

    /** Focused picker row center in root pixels, tracked by EdgeMorph's single morphing capsule. */
    var pickerBeadTargetY by mutableFloatStateOf(0f)
    var pickerBeadNeedsAttention by mutableStateOf(false)
    var pickerBeadHasFocus by mutableStateOf(false)

    /** Set when selecting a conversation from the picker so the picker morphs into the card. */
    var leftViaPicker by mutableStateOf(false)
    var pickerMorphFinished by mutableStateOf(false)

    val isPickerMorphing: Boolean get() = leftViaPicker && !pickerMorphFinished

    // Launch snapshot frozen right before invoking onOpen(), eliminating drag-end snap-back.
    var hasLaunched by mutableStateOf(false)

    /** It was pushed back into the edge, and what is left is to go. */
    var isRetreating by mutableStateOf(false)
        private set

    var launchOffsetX by mutableFloatStateOf(0f)
    var launchOffsetY by mutableFloatStateOf(0f)
    var launchVelocityY by mutableFloatStateOf(0f)
    var launchDownProgress by mutableFloatStateOf(0f)

    // Full-screen wash when quick-flicking left or selecting "Search conversations".
    var isFlickExpanding by mutableStateOf(false)
    var flickOriginRect by mutableStateOf<Rect?>(null)
    private val flickExpanding = Animatable(0f)
    val flickExpand: Float get() = flickExpanding.value

    private val leaving = Animatable(0f)
    private val tearing = Animatable(0f)
    private val flowing = Animatable(0f)
    private var fastTearRequested by mutableStateOf(false)

    // IME-aware live target tracking so the blob curves straight into the rising composer.
    private val targetLeft = Animatable(0f)
    private val targetTop = Animatable(0f)
    private val targetRight = Animatable(0f)
    private val targetBottom = Animatable(0f)
    private var hasTrackedTarget by mutableStateOf(false)
    private var trackTargetJob: Job? = null

    // Live card-target tracking so a picker-to-card morph smoothly adapts as full Markdown arrives.
    private val cardLeft = Animatable(0f)
    private val cardTop = Animatable(0f)
    private val cardRight = Animatable(0f)
    private val cardBottom = Animatable(0f)
    private var hasTrackedCardTarget by mutableStateOf(false)
    private var trackCardTargetJob: Job? = null
    private var springBackJob: Job? = null

    /** From inside the edge to where it floats, and a little beyond before it comes to rest. */
    val out: Float get() = leaving.value

    /** From the moment its neck is gone until both ends of that have drawn back. */
    val torn: Float get() = tearing.value
    val flowed: Float get() = flowing.value

    /** Whether early swipe forced immediate tear-off so depth should not stall at TEARS_AT. */
    val isFastTearing: Boolean get() = fastTearRequested

    /** The drop has nearly arrived when the content appears on it; picker morph fades per-layer. */
    val contentAlpha: Float
        get() = if (leftViaPicker) 1f else flowed.within(0.70f, 0.90f)

    /** The outline of the drop on its way to the content. */
    val blob: Rect?
        get() {
            val from = orbBounds ?: return null
            return blobOnTheWay(from, trackedTarget ?: return from, flowed)
        }

    /** Smoothly spring-tracked target rect that absorbs abrupt IME inset jumps mid-flight. */
    val trackedTarget: Rect?
        get() = if (hasTrackedTarget) {
            Rect(targetLeft.value, targetTop.value, targetRight.value, targetBottom.value)
        } else {
            target
        }

    /** Smoothly spring-tracked destination rect of the overlay conversation card. */
    val trackedCardTarget: Rect?
        get() = if (hasTrackedCardTarget) {
            Rect(cardLeft.value, cardTop.value, cardRight.value, cardBottom.value)
        } else {
            cardTarget
        }

    /** Current interpolated root bounds of the card while morphing from the floating picker. */
    val currentPickerMorphRect: Rect?
        get() {
            if (!isPickerMorphing) return null
            val from = pickerOriginRect ?: return null
            val to = trackedCardTarget ?: return from
            return lerp(from, to, flowed.coerceIn(0f, 1f))
        }

    suspend fun emerge() = coroutineScope {
        val emergeJob = launch {
            leaving.animateTo(1f, spring(dampingRatio = 0.62f, stiffness = 120f))
        }
        snapshotFlow { out >= TEARS_AT || fastTearRequested }.first { it }
        if (fastTearRequested && out < TEARS_AT) {
            emergeJob.cancel()
            launch { leaving.animateTo(1f, spring(dampingRatio = 0.92f, stiffness = 720f)) }
            tearing.animateTo(1f, tween(FAST_TEAR_MS, easing = LinearOutSlowInEasing))
        } else {
            tearing.animateTo(1f, tween(TEAR_MS, easing = LinearOutSlowInEasing))
        }
    }

    /** Back into the edge, as quick as a thumb that is already on its way. */
    suspend fun retreat() {
        cancelSpringBack()
        isTouching = false
        isRetreating = true
        // Stiffer than any spring of the scheme, and without a swing: whoever cancels does not wait.
        leaving.animateTo(0f, spring(dampingRatio = 1f, stiffness = 1_600f, visibilityThreshold = 0.05f))
    }

    suspend fun leaveEdge() {
        if (leftViaPicker) {
            fastTearRequested = true
            if (pickerOriginRect == null) {
                flowing.snapTo(1f)
                pickerMorphFinished = true
                return
            }
            val initialCard = snapshotFlow { cardTarget }.first { it != null } ?: run {
                flowing.snapTo(1f)
                pickerMorphFinished = true
                return
            }
            initTrackedCardTarget(initialCard)
            flowing.animateTo(
                targetValue = 1f,
                animationSpec = spring(dampingRatio = 0.86f, stiffness = 250f),
            )
            pickerMorphFinished = true
            return
        }
        if (torn == 0f) {
            fastTearRequested = true
        }
        val initialTarget = snapshotFlow { target }.first { it != null } ?: return
        initTrackedTarget(initialTarget)
        val startY = orbRestCenterY + launchOffsetY
        val verticalDist = (initialTarget.center.y - startY).coerceAtLeast(MIN_FLIGHT_DISTANCE_PX)
        val normalizedVelocity = if (launchVelocityY > 0f) {
            (launchVelocityY / verticalDist).coerceIn(0f, MAX_LAUNCH_VELOCITY)
        } else {
            0f
        }
        flowing.animateTo(
            targetValue = 1f,
            animationSpec = spring(dampingRatio = 0.86f, stiffness = 240f),
            initialVelocity = normalizedVelocity,
        )
    }

    fun updateTrackedTarget(rect: Rect, scope: CoroutineScope) {
        trackTargetJob?.cancel()
        if (!hasTrackedTarget || flowed >= 0.96f || leftViaPicker) {
            trackTargetJob = scope.launch {
                targetLeft.snapTo(rect.left)
                targetTop.snapTo(rect.top)
                targetRight.snapTo(rect.right)
                targetBottom.snapTo(rect.bottom)
                hasTrackedTarget = true
            }
            return
        }
        val spec = spring<Float>(dampingRatio = 0.95f, stiffness = 900f)
        trackTargetJob = scope.launch {
            launch { targetLeft.animateTo(rect.left, spec) }
            launch { targetTop.animateTo(rect.top, spec) }
            launch { targetRight.animateTo(rect.right, spec) }
            launch { targetBottom.animateTo(rect.bottom, spec) }
        }
    }

    private suspend fun initTrackedTarget(rect: Rect) {
        if (hasTrackedTarget) return
        trackTargetJob?.cancel()
        targetLeft.snapTo(rect.left)
        targetTop.snapTo(rect.top)
        targetRight.snapTo(rect.right)
        targetBottom.snapTo(rect.bottom)
        hasTrackedTarget = true
    }

    fun updateTrackedCardTarget(rect: Rect, scope: CoroutineScope) {
        trackCardTargetJob?.cancel()
        if (!hasTrackedCardTarget || !isPickerMorphing) {
            trackCardTargetJob = scope.launch {
                cardLeft.snapTo(rect.left)
                cardTop.snapTo(rect.top)
                cardRight.snapTo(rect.right)
                cardBottom.snapTo(rect.bottom)
                hasTrackedCardTarget = true
            }
            return
        }
        val spec = spring<Float>(dampingRatio = 0.92f, stiffness = 620f)
        trackCardTargetJob = scope.launch {
            launch { cardLeft.animateTo(rect.left, spec) }
            launch { cardTop.animateTo(rect.top, spec) }
            launch { cardRight.animateTo(rect.right, spec) }
            launch { cardBottom.animateTo(rect.bottom, spec) }
        }
    }

    private suspend fun initTrackedCardTarget(rect: Rect) {
        if (hasTrackedCardTarget) return
        trackCardTargetJob?.cancel()
        cardLeft.snapTo(rect.left)
        cardTop.snapTo(rect.top)
        cardRight.snapTo(rect.right)
        cardBottom.snapTo(rect.bottom)
        hasTrackedCardTarget = true
    }

    fun applyGestureSnapshot(snapshot: OrbGestureSnapshot) {
        isTouching = snapshot.isTouching
        dragOffsetX = snapshot.dragOffset.x
        dragOffsetY = snapshot.dragOffset.y
        downProgress = snapshot.downProgress
        downCommitted = snapshot.downCommitted
        leftProgress = snapshot.leftProgress
        rightCommitted = snapshot.rightCommitted
        pickerEngaged = snapshot.pickerEngaged
        pickerTarget = snapshot.pickerTarget
        inCancelZone = snapshot.inCancelZone
        cancelProgress = snapshot.cancelProgress
        scrubOffsetY = snapshot.scrubOffsetY
    }

    fun captureLaunch(offsetX: Float, offsetY: Float, velocityY: Float, downProgress: Float) {
        springBackJob?.cancel()
        springBackJob = null
        isTouching = false
        pickerEngaged = false
        inCancelZone = false
        cancelProgress = 0f
        leftProgress = 0f
        launchOffsetX = offsetX
        launchOffsetY = offsetY
        launchVelocityY = velocityY.coerceAtLeast(0f)
        launchDownProgress = downProgress.coerceAtLeast(0f)
        dragOffsetX = offsetX
        dragOffsetY = offsetY
        this.downProgress = launchDownProgress
        hasLaunched = true
    }

    fun cancelSpringBack() {
        springBackJob?.cancel()
        springBackJob = null
    }

    fun beginPickerMorph(selectedIndex: Int) {
        springBackJob?.cancel()
        springBackJob = null
        pickerOriginRect = pickerCards[selectedIndex] ?: pickerBounds
        selectedPickerIndex = selectedIndex
        leftViaPicker = true
        pickerMorphFinished = false
        isTouching = false
        pickerEngaged = false
        inCancelZone = false
        cancelProgress = 0f
        leftProgress = 0f
        dragOffsetX = 0f
        dragOffsetY = 0f
        downProgress = 0f
    }

    fun endTouchForFlick() {
        springBackJob?.cancel()
        springBackJob = null
        isTouching = false
        pickerEngaged = false
    }

    fun endTouchAndSpringBack(scope: CoroutineScope) {
        if (hasLaunched) return
        isTouching = false
        downCommitted = false
        rightCommitted = false
        pickerEngaged = false
        inCancelZone = false
        springBackJob?.cancel()
        val startX = dragOffsetX
        val startY = dragOffsetY
        val startDown = downProgress
        val startLeft = leftProgress
        val startScrub = scrubOffsetY
        val spec = spring<Float>(dampingRatio = 0.72f, stiffness = 460f)
        // Leave cancelProgress latched until pickerMorph finishes closing so releasing from the
        // cancel edge never spikes capsuleT back upward or brightens the fading picker sheet.
        springBackJob = scope.launch {
            coroutineScope {
                if (startX != 0f) {
                    launch { animate(startX, 0f, animationSpec = spec) { v, _ -> dragOffsetX = v } }
                }
                if (startY != 0f) {
                    launch { animate(startY, 0f, animationSpec = spec) { v, _ -> dragOffsetY = v } }
                }
                if (startDown != 0f) {
                    launch { animate(startDown, 0f, animationSpec = spec) { v, _ -> downProgress = v } }
                }
                if (startLeft != 0f) {
                    launch { animate(startLeft, 0f, animationSpec = spec) { v, _ -> leftProgress = v } }
                }
                if (startScrub != 0f) {
                    launch { animate(startScrub, 0f, animationSpec = spec) { v, _ -> scrubOffsetY = v } }
                }
            }
            if (!pickerEngaged && !isPickerMorphing) {
                pickerTarget = PickerTarget.None
            }
        }
    }

    suspend fun startFlickExpand(origin: Rect?, onComplete: () -> Unit) {
        if (isFlickExpanding) return
        isFlickExpanding = true
        flickOriginRect = origin
        flickExpanding.snapTo(0f)
        flickExpanding.animateTo(
            targetValue = 1f,
            animationSpec = tween(durationMillis = FLICK_EXPAND_MS, easing = FastOutSlowInEasing),
        )
        onComplete()
    }
}

/**
 * A tap on the drop or a swipe down calls [onOpen] while it listens; a swipe left morphs the orb
 * directly into the floating conversation picker's vertical track capsule, or quick-flicks straight
 * to conversations. [onBeat] is called each time that the shape in it starts to change into the next
 * one.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun EdgeMorph(
    state: EdgeMorphState,
    mascot: MascotState,
    level: () -> Float,
    isListening: Boolean,
    onOpen: () -> Unit,
    onBeat: () -> Unit,
    pickerConversations: List<PickerConversation> = emptyList(),
    onSwipeDownThreshold: () -> Unit = {},
    onPushBackThreshold: () -> Unit = {},
    /** At once, while the rest of it still goes back; [onRetreated] is when nothing of it is left. */
    onPushedBack: () -> Unit = {},
    onRetreated: () -> Unit = {},
    onPickerEngaged: () -> Unit = {},
    onPickerHover: (Long?) -> Unit = {},
    onPickerHoverSearchConversations: () -> Unit = {},
    onCancelLatchChanged: (Boolean) -> Unit = {},
    onPickerCancelled: () -> Unit = {},
    onSelectPickedConversation: (PickerConversation) -> Unit = {},
    onOpenConversationsSeamless: () -> Unit = {},
    onOpenSearchConversationsSeamless: () -> Unit = {},
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val pill = colors.surfaceContainerHighest
    // The one of the two that is light, in both modes: it is on black.
    val primaryGlow = if (colors.primary.luminance() > 0.35f) colors.primary else colors.inversePrimary
    val scope = rememberCoroutineScope()

    val currentIsListening by rememberUpdatedState(isListening)
    val currentConversations by rememberUpdatedState(pickerConversations)
    val currentOnOpen by rememberUpdatedState(onOpen)
    val currentOnSwipeDownThreshold by rememberUpdatedState(onSwipeDownThreshold)
    val currentOnPushBackThreshold by rememberUpdatedState(onPushBackThreshold)
    val currentOnPushedBack by rememberUpdatedState(onPushedBack)
    val currentOnRetreated by rememberUpdatedState(onRetreated)
    val currentOnPickerEngaged by rememberUpdatedState(onPickerEngaged)
    val currentOnPickerHover by rememberUpdatedState(onPickerHover)
    val currentOnPickerHoverSearch by rememberUpdatedState(onPickerHoverSearchConversations)
    val currentOnCancelLatchChanged by rememberUpdatedState(onCancelLatchChanged)
    val currentOnPickerCancelled by rememberUpdatedState(onPickerCancelled)
    val currentOnSelectPicked by rememberUpdatedState(onSelectPickedConversation)
    val currentOnOpenConversationsSeamless by rememberUpdatedState(onOpenConversationsSeamless)
    val currentOnOpenSearchConversationsSeamless by rememberUpdatedState(onOpenSearchConversationsSeamless)

    LaunchedEffect(state) {
        launch {
            snapshotFlow { state.target }.collect { rect ->
                if (rect != null) state.updateTrackedTarget(rect, this)
            }
        }
        launch {
            snapshotFlow { state.cardTarget }.collect { rect ->
                if (rect != null) state.updateTrackedCardTarget(rect, this)
            }
        }
    }

    val loudness by animateFloatAsState(
        level(),
        spring(dampingRatio = 0.6f, stiffness = 420f),
        label = "assistantLoudness",
    )
    LaunchedEffect(mascot, isListening) {
        if (isListening) mascot.bounds = { state.orbBounds ?: Rect.Zero }
    }
    // It is a shape that comes out of the edge, and there it opens its eyes.
    LaunchedEffect(mascot) {
        if (!isListening) return@LaunchedEffect
        mascot.eyes.snapTo(0f)
        snapshotFlow { state.out > EYES_OPEN_AT || state.isTouching }.first { it }
        mascot.react(Wakes)
        mascot.eyes.animateTo(1f, spring(dampingRatio = 0.5f, stiffness = 170f))
    }
    val isSheetOpen = state.pickerEngaged && !state.inCancelZone
    val capsuleAnim = remember { Animatable(0f) }
    LaunchedEffect(isSheetOpen, state.isPickerMorphing) {
        if (isSheetOpen || state.isPickerMorphing) {
            capsuleAnim.animateTo(
                targetValue = 1f,
                animationSpec = spring(dampingRatio = 0.76f, stiffness = 480f),
            )
        } else {
            // Let the picker sheet finish collapsing into the right edge before swelling the
            // vertical capsule back into the listening orb so both never appear behind each other.
            if (capsuleAnim.value > 0.001f) {
                delay(CANCEL_ORB_REFORM_DELAY_MS)
            }
            capsuleAnim.animateTo(
                targetValue = 0f,
                animationSpec = spring(dampingRatio = 0.72f, stiffness = 360f),
            )
        }
    }
    val capsuleT = if (state.isPickerMorphing) 1f else capsuleAnim.value.coerceIn(0f, 1f)
    val tug by animateFloatAsState(
        targetValue = smoothStep(state.cancelProgress.coerceIn(0f, 1f)),
        animationSpec = spring(dampingRatio = 0.85f, stiffness = 620f),
        label = "edgeOrbMagneticTug",
    )

    val beadAccent by animateColorAsState(
        targetValue = when {
            state.inCancelZone || !state.pickerBeadHasFocus -> colors.onSurfaceVariant
            state.pickerBeadNeedsAttention -> colors.needsYou
            else -> primaryGlow
        },
        animationSpec = motion.fastEffectsSpec(),
        label = "edgeBeadAccent",
    )
    val focusIntensity by animateFloatAsState(
        targetValue = if (state.pickerBeadHasFocus && !state.inCancelZone) 1f else 0f,
        animationSpec = motion.fastEffectsSpec(),
        label = "edgeBeadFocus",
    )

    val pickerSettled = !state.pickerEngaged && !state.isPickerMorphing && capsuleT <= 0.001f
    LaunchedEffect(state, pickerSettled) {
        if (pickerSettled) {
            if (state.cancelProgress != 0f) state.cancelProgress = 0f
            if (state.pickerBeadTargetY != 0f) state.pickerBeadTargetY = 0f
            if (state.pickerBeadHasFocus) state.pickerBeadHasFocus = false
            if (state.pickerBeadNeedsAttention) state.pickerBeadNeedsAttention = false
            if (state.pickerTarget != PickerTarget.None) state.pickerTarget = PickerTarget.None
        }
    }

    // Only while there is something that floats: it would wake the screen in every frame.
    val isAfloat by remember(state) { derivedStateOf { state.flowed < LANDED } }
    val floating = rememberBeatClock(FLOAT_MS, isRunning = isAfloat) {}
    fun phase() = floating.longValue % FLOAT_MS * 2 * PI.toFloat() / FLOAT_MS
    val path = remember { Path() }
    val density = LocalDensity.current
    val currentDensity by rememberUpdatedState(density.density)

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val center = orbCenterDp(maxWidth, maxHeight)
        val screenWidthPx = with(density) { maxWidth.toPx() }
        val centerPx = with(density) { center.toPx() }
        val currentScreenWidthPx by rememberUpdatedState(screenWidthPx)
        var hitBoxOrigin by remember { mutableStateOf(Offset.Zero) }

        val beadYTarget = if ((isSheetOpen || state.isPickerMorphing) && state.pickerBeadTargetY > 0f) {
            state.pickerBeadTargetY
        } else {
            centerPx + if (state.hasLaunched) state.launchOffsetY else state.dragOffsetY
        }
        val beadY by animateFloatAsState(
            targetValue = beadYTarget,
            animationSpec = spring(dampingRatio = 0.72f, stiffness = 460f),
            label = "edgeBeadY",
        )

        LaunchedEffect(state, centerPx) {
            state.orbRestCenterY = centerPx
        }

        Canvas(Modifier.fillMaxSize()) {
            if (state.leftViaPicker && (!state.isPickerMorphing || state.flowed >= 0.30f)) return@Canvas
            val flightAlpha = 1f - state.flowed.within(0.76f, LANDED)
            if (flightAlpha <= 0.001f) return@Canvas

            val effOffsetX = if (state.hasLaunched) state.launchOffsetX else state.dragOffsetX
            val effOffsetY = if (state.hasLaunched) state.launchOffsetY else state.dragOffsetY
            val effDownProgress = if (state.hasLaunched) {
                state.launchDownProgress * (1f - state.flowed.within(0f, 0.14f))
            } else {
                state.downProgress
            }
            val effLeftProgress = if (state.hasLaunched) 0f else state.leftProgress * (1f - capsuleT)
            val bob = sin(phase()) * BOB.toPx() * state.torn *
                (1f - state.flowed.within(0f, 0.15f)) * (1f - capsuleT)

            val drop = Drop(
                edge = size.width,
                center = center.toPx() + effOffsetY + bob,
                offsetX = effOffsetX,
                radius = RADIUS.toPx(),
                rest = REST.toPx(),
                out = state.out,
                torn = state.torn,
                fastTear = state.isFastTearing,
                loudness = loudness,
                phase = phase(),
                downProgress = effDownProgress,
                leftProgress = effLeftProgress,
            )
            state.orbBounds = drop.ball

            if (!state.hasLaunched && capsuleT > 0.001f) {
                val tuckT = if (state.isPickerMorphing) state.flowed.within(0f, 0.28f) else 0f
                val shrink = lerp(1f, 0.65f, tuckT)
                val tuckFade = 1f - tuckT
                val capsuleAlpha = flightAlpha * tuckFade
                if (capsuleAlpha <= 0.001f) return@Canvas

                val tugFactor = if (state.isPickerMorphing) 0f else tug
                val w = BEAD_WIDTH.toPx() * shrink * lerp(1f, 1.10f, tugFactor)
                val h = BEAD_HEIGHT.toPx() * shrink * lerp(1f, 0.90f, tugFactor)
                val restLaneX = size.width - BEAD_LANE_CENTER_END.toPx() + 5.dp.toPx() * tugFactor
                val morphRect = state.currentPickerMorphRect
                val capsuleCenterX = if (state.isPickerMorphing && morphRect != null) {
                    lerp(
                        restLaneX,
                        (morphRect.right - w / 2f).coerceAtMost(size.width - 12.dp.toPx()),
                        tuckT,
                    )
                } else {
                    restLaneX
                }
                val capsuleRect = Rect(
                    left = capsuleCenterX - w / 2f,
                    top = beadY - h / 2f,
                    right = capsuleCenterX + w / 2f,
                    bottom = beadY + h / 2f,
                )

                // Interpolate directly from the orb outline to the capsule outline so morphedRect
                // matches the path's exact bounds and center at every frame (no double-lerp lag).
                val t = smoothStep(capsuleT)
                val morphedRect = lerp(drop.ball, capsuleRect, t)
                val capsuleCorner = (minOf(capsuleRect.width, capsuleRect.height) / 2f).coerceAtLeast(0.5f)
                val capsuleOutline = RoundedOutline(capsuleRect, capsuleCorner)

                path.rewind()
                drop.traceRemains(path)
                path.trace { lerp(drop.ballAt(2 * PI.toFloat() * it), capsuleOutline.at(it), t) }

                val glowWeight = capsuleT.within(0.45f, 1f) *
                    focusIntensity *
                    (1f - 0.35f * tugFactor) *
                    capsuleAlpha
                if (glowWeight > 0.005f) {
                    val glowPad = 5.dp.toPx() * capsuleT
                    val morphedCorner = minOf(morphedRect.width, morphedRect.height) / 2f
                    drawRoundRect(
                        color = beadAccent,
                        topLeft = Offset(morphedRect.left - glowPad, morphedRect.top - glowPad),
                        size = Size(morphedRect.width + glowPad * 2f, morphedRect.height + glowPad * 2f),
                        cornerRadius = CornerRadius(morphedCorner + glowPad, morphedCorner + glowPad),
                        alpha = 0.30f * glowWeight,
                    )
                }

                drawPath(path, Color.Black, alpha = capsuleAlpha)

                val coreT = capsuleT.within(0.40f, 0.88f)
                val coreAlpha = (0.50f + 0.50f * focusIntensity) * coreT * capsuleAlpha
                if (coreAlpha > 0.005f) {
                    val coreW = 4.dp.toPx() * shrink
                    val coreH = 18.dp.toPx() * shrink * lerp(0.3f, 1f, coreT)
                    drawRoundRect(
                        color = beadAccent,
                        topLeft = Offset(morphedRect.center.x - coreW / 2f, morphedRect.center.y - coreH / 2f),
                        size = Size(coreW, coreH),
                        cornerRadius = CornerRadius(coreW / 2f, coreW / 2f),
                        alpha = coreAlpha,
                    )
                }
            } else {
                path.rewind()
                val to = state.trackedTarget
                if (to == null || state.flowed == 0f) {
                    drop.trace(path)
                } else {
                    val blob = blobOnTheWay(drop.ball, to, state.flowed)
                    // Round at launch, then relax to the composer pill radius as the blob lands.
                    val round = minOf(blob.height, blob.width) / 2
                    val corner = lerp(
                        round,
                        minOf(round, (PILL_HEIGHT / 2).toPx()),
                        state.flowed.within(0.24f, 0.78f),
                    )
                    val outline = RoundedOutline(blob, corner)
                    // What is left at the edge, and the ripples of the ball, go on until they are gone.
                    drop.traceRemains(path)
                    val settled = state.flowed.within(0f, 0.14f)
                    path.trace { lerp(drop.ballAt(2 * PI.toFloat() * it), outline.at(it), settled) }
                }
                drawPath(
                    path,
                    lerp(Color.Black, pill, state.flowed.within(0.10f, 0.58f)),
                    alpha = flightAlpha,
                )
            }
        }

        if (state.flowed < 0.25f && !state.leftViaPicker) {
            val capsuleFade = 1f - capsuleT.within(0f, 0.28f)
            // The mascot takes its place there and goes on from it, so it must not stay behind.
            val shapeFade = (1f - state.flowed.within(0f, 0.08f)) * capsuleFade
            if (shapeFade > 0.005f) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .offset(y = center - TOUCH / 2)
                        .size(TOUCH)
                        .graphicsLayer {
                            val effOffsetX = if (state.hasLaunched) state.launchOffsetX else state.dragOffsetX
                            val effOffsetY = if (state.hasLaunched) state.launchOffsetY else state.dragOffsetY
                            val bob = sin(phase()) * BOB.toPx() * state.torn *
                                (1f - state.flowed.within(0f, 0.15f)) * (1f - capsuleT)
                            val dropDepth = depthOf(
                                if (state.torn == 0f && !state.isFastTearing) {
                                    state.out.coerceAtMost(TEARS_AT)
                                } else {
                                    state.out
                                },
                                RADIUS.toPx(),
                                REST.toPx(),
                            )
                            val t = smoothStep(capsuleT)
                            val dropCenterX = screenWidthPx - dropDepth + effOffsetX
                            val dropCenterY = centerPx + effOffsetY + bob
                            val tugFactor = if (state.isPickerMorphing) 0f else tug
                            val capsuleCenterX = screenWidthPx - BEAD_LANE_CENTER_END.toPx() + 5.dp.toPx() * tugFactor
                            val targetCenterX = lerp(dropCenterX, capsuleCenterX, t)
                            val targetCenterY = lerp(dropCenterY, beadY, t)
                            translationX = targetCenterX - (screenWidthPx - size.width / 2f)
                            translationY = targetCenterY - centerPx
                            val launchScale = lerp(1f, 0.72f, state.flowed.within(0f, 0.24f))
                            val capsuleScale = lerp(0.35f, 1f, capsuleFade)
                            val stretch = teardropScale(
                                if (state.hasLaunched) state.launchDownProgress else state.downProgress,
                            )
                            scaleX = launchScale * capsuleScale * lerp(1f, stretch.x, 0.5f)
                            scaleY = launchScale * capsuleScale * lerp(1f, stretch.y, 0.5f)
                            alpha = state.out.within(0.45f, 0.9f) * shapeFade
                        },
                ) {
                    Box(
                        Modifier
                            .align(Alignment.Center)
                            .graphicsLayer {
                                scaleX = 1f + 0.22f * loudness
                                scaleY = scaleX
                            },
                        Alignment.Center,
                    ) {
                        rememberBeatClock(BEAT_MS) {
                            if (isListening && !state.pickerEngaged) {
                                onBeat()
                                // So that the tick belongs to what is seen.
                                mascot.beat()
                            }
                        }
                        ComputerMascot(mascot, Modifier.size(ORB_FACE).progressSemantics())
                    }
                }
            }

            // Stationary touch hit-box: never applies visual drag translation to itself so pointer
            // coordinates stay in a stable root space and system back gestures are excluded here.
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .offset(y = center - TOUCH / 2)
                    .size(TOUCH)
                    .systemGestureExclusion()
                    .onGloballyPositioned { hitBoxOrigin = it.positionInRoot() }
                    .then(
                        if (!isListening) {
                            Modifier
                        } else {
                            Modifier.semantics {
                                contentDescription = "Listening. Tap to type."
                                onClick(label = "Type") {
                                    currentOnOpen()
                                    true
                                }
                            }
                        },
                    )
                    .pointerInput(state) {
                        val tracker = OrbGestureTracker()
                        awaitEachGesture {
                            val down = awaitFirstDown(requireUnconsumed = false)
                            val isLeaving = state.isFlickExpanding || state.hasLaunched || state.isRetreating
                            if (!currentIsListening || isLeaving) {
                                return@awaitEachGesture
                            }

                            state.cancelSpringBack()
                            val pointerId = down.id
                            var lastRootX = hitBoxOrigin.x + down.position.x
                            var lastRootY = hitBoxOrigin.y + down.position.y
                            var lastTimeMs = down.uptimeMillis

                            val downSnapshot = tracker.onDown(
                                x = lastRootX,
                                y = lastRootY,
                                timeMs = lastTimeMs,
                                screenWidthPx = currentScreenWidthPx,
                                density = currentDensity,
                            )
                            state.applyGestureSnapshot(downSnapshot)

                            var prevDownCommitted = false
                            var prevRightCommitted = false
                            var prevPickerEngaged = false
                            var prevInCancelZone = false
                            var prevPickerTarget: PickerTarget = PickerTarget.None
                            var committedEarly = false
                            var cancelled = false

                            try {
                                while (true) {
                                    val event = awaitPointerEvent()
                                    val change = event.changes.firstOrNull { it.id == pointerId } ?: break
                                    lastRootX = hitBoxOrigin.x + change.position.x
                                    lastRootY = hitBoxOrigin.y + change.position.y
                                    lastTimeMs = change.uptimeMillis

                                    if (!change.pressed) {
                                        if (change.changedToUp()) {
                                            change.consume()
                                        } else {
                                            cancelled = true
                                        }
                                        break
                                    }

                                    val (snapshot, moveResult) = tracker.onMove(
                                        x = lastRootX,
                                        y = lastRootY,
                                        timeMs = lastTimeMs,
                                        itemCount = currentConversations.size,
                                    )
                                    if (snapshot.direction != OrbGestureDirection.UNDECIDED) {
                                        change.consume()
                                    }
                                    state.applyGestureSnapshot(snapshot)

                                    if (snapshot.downCommitted && !prevDownCommitted) {
                                        currentOnSwipeDownThreshold()
                                    }
                                    prevDownCommitted = snapshot.downCommitted
                                    if (snapshot.rightCommitted && !prevRightCommitted) {
                                        currentOnPushBackThreshold()
                                    }
                                    prevRightCommitted = snapshot.rightCommitted

                                    if (snapshot.pickerEngaged && !prevPickerEngaged) {
                                        prevPickerEngaged = true
                                        prevInCancelZone = snapshot.inCancelZone
                                        // Seed target without emitting PICKER_TICK so PICKER_OPEN is not stomped.
                                        prevPickerTarget = snapshot.pickerTarget
                                        currentOnPickerEngaged()
                                    } else if (snapshot.pickerEngaged && snapshot.inCancelZone != prevInCancelZone) {
                                        prevInCancelZone = snapshot.inCancelZone
                                        prevPickerTarget = snapshot.pickerTarget
                                        if (snapshot.inCancelZone) {
                                            currentOnPickerHover(null)
                                        }
                                        currentOnCancelLatchChanged(snapshot.inCancelZone)
                                    } else if (snapshot.pickerEngaged && snapshot.pickerTarget != prevPickerTarget) {
                                        prevPickerTarget = snapshot.pickerTarget
                                        when (val target = snapshot.pickerTarget) {
                                            is PickerTarget.Item -> {
                                                currentOnPickerHover(
                                                    currentConversations.getOrNull(target.index)?.conversationId,
                                                )
                                            }

                                            PickerTarget.SearchConversations -> currentOnPickerHoverSearch()
                                            PickerTarget.None -> currentOnPickerHover(null)
                                        }
                                    }

                                    if (moveResult is OrbGestureResult.SwipeDownOpenTyping) {
                                        committedEarly = true
                                        change.consume()
                                        state.captureLaunch(
                                            offsetX = snapshot.dragOffset.x,
                                            offsetY = moveResult.visualOffsetY,
                                            velocityY = moveResult.velocityYPxPerSec,
                                            downProgress = snapshot.downProgress,
                                        )
                                        currentOnOpen()
                                        break
                                    }
                                }
                            } catch (e: CancellationException) {
                                val cancelResult = tracker.onCancel()
                                state.endTouchAndSpringBack(scope)
                                if (cancelResult is OrbGestureResult.PickerCancelled || prevPickerEngaged) {
                                    currentOnPickerCancelled()
                                }
                                throw e
                            }

                            if (committedEarly) return@awaitEachGesture

                            if (cancelled) {
                                val cancelResult = tracker.onCancel()
                                state.endTouchAndSpringBack(scope)
                                if (cancelResult is OrbGestureResult.PickerCancelled || prevPickerEngaged) {
                                    currentOnPickerCancelled()
                                }
                                return@awaitEachGesture
                            }

                            val result = tracker.onUp(
                                x = lastRootX,
                                y = lastRootY,
                                timeMs = lastTimeMs,
                                itemCount = currentConversations.size,
                            )
                            when (result) {
                                OrbGestureResult.TapOpenTyping -> {
                                    state.captureLaunch(
                                        offsetX = state.dragOffsetX,
                                        offsetY = state.dragOffsetY,
                                        velocityY = 0f,
                                        downProgress = state.downProgress,
                                    )
                                    currentOnOpen()
                                }

                                is OrbGestureResult.SwipeDownOpenTyping -> {
                                    state.captureLaunch(
                                        offsetX = state.dragOffsetX,
                                        offsetY = result.visualOffsetY,
                                        velocityY = result.velocityYPxPerSec,
                                        downProgress = state.downProgress,
                                    )
                                    currentOnOpen()
                                }

                                OrbGestureResult.QuickFlickOpenConversations -> {
                                    val origin = if (prevPickerEngaged) {
                                        state.pickerBounds ?: state.orbBounds
                                    } else {
                                        state.orbBounds ?: state.pickerBounds
                                    }
                                    state.endTouchForFlick()
                                    scope.launch {
                                        state.startFlickExpand(origin) {
                                            currentOnOpenConversationsSeamless()
                                        }
                                    }
                                }

                                OrbGestureResult.PickerSelectSearchConversations -> {
                                    val origin = state.pickerCards[SEARCH_CARD] ?: state.pickerBounds ?: state.orbBounds
                                    state.endTouchForFlick()
                                    scope.launch {
                                        state.startFlickExpand(origin) {
                                            currentOnOpenSearchConversationsSeamless()
                                        }
                                    }
                                }

                                is OrbGestureResult.PickerSelectConversation -> {
                                    val picked = currentConversations.getOrNull(result.index)
                                    if (picked != null) {
                                        state.beginPickerMorph(result.index)
                                        currentOnSelectPicked(picked)
                                    } else {
                                        state.endTouchAndSpringBack(scope)
                                        currentOnPickerCancelled()
                                    }
                                }

                                OrbGestureResult.PickerCancelled -> {
                                    state.endTouchAndSpringBack(scope)
                                    currentOnPickerCancelled()
                                }

                                OrbGestureResult.PushedBack -> {
                                    // It stops listening first: a last word that is still recognized would be sent.
                                    currentOnPushedBack()
                                    scope.launch {
                                        state.retreat()
                                        currentOnRetreated()
                                    }
                                }

                                OrbGestureResult.None -> {
                                    state.endTouchAndSpringBack(scope)
                                }
                            }
                        }
                    },
            )
        }
    }
}

/**
 * Fast expanding background-colored wash that unfolds from the picker or orb to full screen when
 * quick-flicking left or selecting "Search conversations", masking the activity handoff cleanly.
 */
@Composable
internal fun FlickExpandWash(state: EdgeMorphState, modifier: Modifier = Modifier) {
    val progress = state.flickExpand
    if (progress <= 0f) return
    val washColor = MaterialTheme.colorScheme.background
    Canvas(modifier.fillMaxSize()) {
        val defaultCenterY = if (size.height > size.width) {
            size.height * SIDE_KEY_CENTER
        } else {
            size.height * 0.5f
        }
        val origin = state.flickOriginRect ?: Rect(
            left = size.width - 140.dp.toPx(),
            top = defaultCenterY - 56.dp.toPx(),
            right = size.width - 16.dp.toPx(),
            bottom = defaultCenterY + 56.dp.toPx(),
        )
        val left = lerp(origin.left, 0f, progress)
        val top = lerp(origin.top, 0f, progress)
        val right = lerp(origin.right, size.width, progress)
        val bottom = lerp(origin.bottom, size.height, progress)
        val corner = lerp(32.dp.toPx(), 0f, progress)
        val alpha = progress.within(0f, 0.35f)
        drawRoundRect(
            color = washColor,
            topLeft = Offset(left, top),
            size = Size((right - left).coerceAtLeast(0f), (bottom - top).coerceAtLeast(0f)),
            cornerRadius = CornerRadius(corner, corner),
            alpha = alpha,
        )
    }
}

/** Of the mascot in the orb. */
internal val ORB_FACE = 40.dp

private val Wakes = listOf(Beat(Mood.HAPPY, 620))
private const val EYES_OPEN_AT = 0.86f
private const val BEAT_MS = 650L

/** Shared resting vertical center of the side-key orb for both [EdgeMorph] and [ConversationPicker]. */
internal fun orbCenterDp(maxWidth: Dp, maxHeight: Dp): Dp =
    maxHeight * (if (maxHeight > maxWidth) SIDE_KEY_CENTER else 0.5f)

/**
 * A ball that has left the edge and becomes [to]. Motion starts on frame 0 with no dead zone: the
 * lower edge leads immediately with the spring's velocity while the upper edge and width follow
 * smoothly, landing together by `flowed = 0.92f`.
 */
private fun blobOnTheWay(ball: Rect, to: Rect, flowed: Float): Rect {
    // Lower edge leads from frame 0 while the upper edge trails strictly behind, guaranteeing the
    // liquid drop stays plump and never pinches thin mid-flight.
    val first = flowed.within(0f, 0.84f)
    val last = minOf(first, smoothStep(flowed.within(0.10f, 0.94f)))
    val wide = smoothStep(flowed.within(0.12f, 0.94f))
    val top = lerp(ball.top, to.top, if (to.top > ball.top) last else first)
    val minHeight = lerp(ball.height, to.height, first)
    val bottom = lerp(ball.bottom, to.bottom, first).coerceAtLeast(top + minHeight)
    return Rect(
        left = lerp(ball.left, to.left, wide),
        top = top,
        right = lerp(ball.right, to.right, wide),
        bottom = bottom,
    )
}

internal fun smoothStep(t: Float): Float {
    val c = t.coerceIn(0f, 1f)
    return c * c * (3f - 2f * c)
}

internal fun Float.within(start: Float, end: Float): Float = ((this - start) / (end - start)).coerceIn(0f, 1f)

/** How far the middle of the drop is from the edge; at first it is just hidden behind it. */
private fun depthOf(out: Float, radius: Float, rest: Float): Float = lerp(-radius, rest, out)

/**
 * A drop that comes out of the right [edge]. Until it tears off, a neck holds it that is as liquid
 * makes it: the outline follows two circles, which touch both the edge and the ball. They come closer
 * the farther the ball is out, and it tears where they meet.
 *
 * Places are given by their depth, which is the distance from the edge, and how far they are below the
 * middle of the ball.
 */
private class Drop(
    private val edge: Float,
    private val center: Float,
    private val offsetX: Float,
    private val radius: Float,
    private val rest: Float,
    private val out: Float,
    private val torn: Float,
    private val fastTear: Boolean,
    private val loudness: Float,
    private val phase: Float,
    private val downProgress: Float,
    private val leftProgress: Float,
) {
    private val baseDepth = depthOf(
        if (torn == 0f && !fastTear) out.coerceAtMost(TEARS_AT) else out,
        radius,
        rest,
    )
    private val depth = baseDepth - offsetX
    private val tearDepth = depthOf(TEARS_AT, radius, rest)

    /** The radius with which the two circles touch each other when the ball is at [tearDepth]. */
    private val tearNeck = (tearDepth + radius) - sqrt(2 * radius * (tearDepth + radius))
    private val neck = lerp(
        radius * 1.4f,
        tearNeck,
        ((baseDepth + radius) / (tearDepth + radius)).coerceIn(0f, 1f),
    )
    private val apart = sqrt(
        ((radius + neck) * (radius + neck) - (baseDepth - neck) * (baseDepth - neck)).coerceAtLeast(0f),
    )

    private val stretch = teardropScale(downProgress)
    private val extraY = (stretch.y - 1f).coerceAtLeast(0f)
    private val leftPull = leftProgress.coerceIn(0f, 1f) * LEFT_PULL_STRETCH

    val ball: Rect
        get() {
            val cx = edge - depth
            val rx = radius * stretch.x * (1f + leftPull)
            val topR = radius * (1f + 0.75f * extraY) / (1f + leftPull * 0.45f)
            val bottomR = radius * (1f + 1.25f * extraY) / (1f + leftPull * 0.45f)
            return Rect(cx - rx, center - topR, cx + rx, center + bottomR)
        }

    fun trace(path: Path) = if (torn == 0f && !fastTear) {
        traceHanging(path)
    } else {
        traceRemains(path)
        traceBall(path)
    }

    private fun traceHanging(path: Path) {
        val angle = atan2(apart, baseDepth - neck)
        path.moveTo(edge, center - apart)
        arc(path, neck, -apart, neck, PI.toFloat(), angle)
        arc(path, baseDepth, 0f, radius, angle - PI.toFloat(), PI.toFloat() - angle)
        arc(path, neck, apart, neck, -angle, -PI.toFloat())
        path.close()
    }

    /** The end of the neck that stays behind draws back into the edge. */
    fun traceRemains(path: Path) {
        val left = 1f - torn.within(0f, 0.8f)
        if (torn == 0f || left == 0f) return
        val half = tearNeck * (0.5f + 0.5f * left)
        path.moveTo(edge, center - half)
        path.quadraticTo(edge, center - half * 0.2f, edge - tearNeck * left, center)
        path.quadraticTo(edge, center + half * 0.2f, edge, center + half)
        path.close()
    }

    private fun traceBall(path: Path) = path.trace { ballAt(2 * PI.toFloat() * it) }

    /**
     * The outline of the free ball, from the side of the edge upwards. Trembles with the voice and
     * pulls into an area-preserving teardrop with the lower half leading under downward drag.
     */
    fun ballAt(angle: Float): Offset {
        val ripple = sin(2 * angle + phase * 2) * (0.012f + 0.035f * loudness) +
            sin(3 * angle - phase * 3) * (0.008f + 0.03f * loudness)
        // The other end of the neck: a tip that draws back into the ball.
        val fromTip = minOf(angle, 2 * PI.toFloat() - angle) / TIP_ANGLE
        val tip = if (fromTip < 1f) (1f - fromTip) * (1f - fromTip) * (1f - torn.within(0f, 0.9f)) else 0f
        val reach = radius * (1f + torn * (ripple + 0.14f * loudness)) + tip * (tearDepth - radius - tearNeck)

        val cosA = cos(angle)
        val sinA = sin(angle)
        // Lower half (sinA < 0) stretches further like liquid gravity; upper neck tapers softly.
        val scaleYAtAngle = (1f + extraY * (1f - 0.25f * sinA)) / (1f + leftPull * 0.45f)
        val leftSideBias = if (cosA < 0f) 1.15f else 0.75f
        val scaleXAtAngle = stretch.x * (1f - 0.10f * extraY * sinA) * (1f + leftPull * leftSideBias)

        return Offset(
            edge - depth + reach * cosA * scaleXAtAngle,
            center - reach * sinA * scaleYAtAngle,
        )
    }

    private fun arc(path: Path, depth: Float, below: Float, radius: Float, from: Float, to: Float) {
        for (index in 0..ARC_POINTS) {
            val angle = lerp(from, to, index / ARC_POINTS.toFloat())
            path.lineTo(edge - depth - radius * cos(angle), center + below + radius * sin(angle))
        }
    }
}

/** The outline of a rounded rectangle, from the middle of its right side upwards. */
private class RoundedOutline(private val rect: Rect, corner: Float) {
    private val corner = corner.coerceAtLeast(1e-3f)
    private val arc = this.corner * PI.toFloat() / 2
    private val flat = (rect.width - 2 * this.corner).coerceAtLeast(0f)
    private val upright = (rect.height - 2 * this.corner).coerceAtLeast(0f)
    private val length = 2 * flat + 2 * upright + 4 * arc

    fun at(way: Float): Offset {
        var left = way.coerceIn(0f, 1f) * length
        if (left <= upright / 2) return Offset(rect.right, rect.center.y - left)
        left -= upright / 2
        if (left <= arc) return onArc(rect.right - corner, rect.top + corner, 0f, left)
        left -= arc
        if (left <= flat) return Offset(rect.right - corner - left, rect.top)
        left -= flat
        if (left <= arc) return onArc(rect.left + corner, rect.top + corner, 90f, left)
        left -= arc
        if (left <= upright) return Offset(rect.left, rect.top + corner + left)
        left -= upright
        if (left <= arc) return onArc(rect.left + corner, rect.bottom - corner, 180f, left)
        left -= arc
        if (left <= flat) return Offset(rect.left + corner + left, rect.bottom)
        left -= flat
        if (left <= arc) return onArc(rect.right - corner, rect.bottom - corner, 270f, left)
        left -= arc
        return Offset(rect.right, rect.bottom - corner - left)
    }

    private fun onArc(x: Float, y: Float, from: Float, along: Float): Offset {
        val angle = Math.toRadians(from.toDouble()).toFloat() + along / corner
        return Offset(x + corner * cos(angle), y - corner * sin(angle))
    }
}

private inline fun Path.trace(at: (Float) -> Offset) {
    for (index in 0..POINTS) {
        val point = at(index / POINTS.toFloat())
        if (index == 0) moveTo(point.x, point.y) else lineTo(point.x, point.y)
    }
    close()
}

/**
 * Where the middle of the side key is on the display's right edge, from its top, measured on a picture
 * of the Galaxy S24 Ultra. Android has a value for it, but Samsung left that at its default.
 */
internal const val SIDE_KEY_CENTER = 0.413f

internal val ORB_RADIUS = 30.dp
internal val ORB_REST = 50.dp

private val RADIUS = ORB_RADIUS
private val REST = ORB_REST
private val BOB = 2.5.dp
private val TOUCH = 96.dp
private val BEAD_WIDTH = 18.dp
private val BEAD_HEIGHT = 44.dp
private val BEAD_LANE_CENTER_END = 36.dp

/** How far out the drop is when it tears off. */
private const val TEARS_AT = 0.94f
private const val TIP_ANGLE = 0.6f
private const val ARC_POINTS = 40
private const val POINTS = 320
private const val TEAR_MS = 280
private const val FAST_TEAR_MS = 110
private const val FLOAT_MS = 3_200L

/** So far on its way to the content nothing is left of the drop. */
private const val LANDED = 0.94f
private const val FLICK_EXPAND_MS = 155
private const val CANCEL_ORB_REFORM_DELAY_MS = 95L
private const val MIN_FLIGHT_DISTANCE_PX = 180f
private const val MAX_LAUNCH_VELOCITY = 3.2f
private const val LEFT_PULL_STRETCH = 0.14f
