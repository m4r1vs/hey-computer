package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.lerp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.assistant.PickerConversation
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.main.ConversationMark
import io.github.m4r1vs.heycomputer.ui.main.ConversationPhase
import io.github.m4r1vs.heycomputer.ui.main.FailedMark
import io.github.m4r1vs.heycomputer.ui.main.UnseenDot
import io.github.m4r1vs.heycomputer.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYouContainer
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * The conversations as a group of cards, like the notifications of the phone: close together, and only round
 * where there is no other next to them. They come out of the side-key orb one after the other while the user
 * scrubs vertically along the right thumb lane. Driven purely by [EdgeMorphState] so a single continuous
 * thumb gesture selects a thread, jumps to conversation search at the bottom, or slides back to
 * the right bezel to cancel.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ConversationPicker(
    state: EdgeMorphState,
    conversations: List<PickerConversation>,
    isLoading: Boolean,
    modifier: Modifier = Modifier,
) {
    val isMorphingToCard = state.isPickerMorphing
    val isSheetOpen = state.pickerEngaged && !state.inCancelZone
    val bloomAnim = remember { Animatable(0f) }
    LaunchedEffect(isSheetOpen, state.leftViaPicker) {
        if (isSheetOpen) {
            // Give EdgeMorph a brief head-start to squeeze the orb into the right-lane capsule
            // before blooming the sheet out from it so both never overlap on open or reopen.
            if (bloomAnim.value <= 0.005f) {
                delay(PICKER_OPEN_DELAY_MS)
            }
            bloomAnim.animateTo(
                targetValue = 1f,
                animationSpec = spring(dampingRatio = 0.72f, stiffness = 440f),
            )
        } else {
            bloomAnim.animateTo(
                targetValue = 0f,
                animationSpec = tween(
                    durationMillis = if (state.leftViaPicker) 100 else PICKER_CLOSE_MS,
                    easing = FastOutSlowInEasing,
                ),
            )
        }
    }
    val bloom = bloomAnim.value
    val tug by animateFloatAsState(
        targetValue = smoothStep(state.cancelProgress.coerceIn(0f, 1f)),
        animationSpec = spring(dampingRatio = 0.85f, stiffness = 620f),
        label = "conversationPickerMagneticTug",
    )

    // Keep row measurements across magnetic-latch cancel/reopen so pulling back left has zero jump.
    val scrollState = rememberScrollState()
    val rowOffsets = remember { mutableStateMapOf<Int, Float>() }
    var pickerHeightPx by remember { mutableIntStateOf(0) }

    if (!isSheetOpen && !isMorphingToCard && bloom <= 0.005f) return

    val colors = MaterialTheme.colorScheme
    val density = LocalDensity.current

    val focusedTarget = state.pickerTarget
    val focusedConversation = (focusedTarget as? PickerTarget.Item)?.let { conversations.getOrNull(it.index) }
    val focusedNeedsAttention = focusedConversation != null &&
        focusedConversation.needsAttention
    val hasFocus = focusedTarget != PickerTarget.None && !state.inCancelZone

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        val orbCenterY = with(density) { orbCenterDp(maxWidth, maxHeight).toPx() }
        val topInsetPx = WindowInsets.statusBars.getTop(density)
        val bottomInsetPx = WindowInsets.navigationBars.getBottom(density)
        val marginPx = with(density) { VERTICAL_MARGIN.toPx() }
        val containerHeightPx = with(density) { maxHeight.toPx() }
        val headerOffsetPx = with(density) { HEADER_ALIGN_OFFSET.toPx() }
        val cardTopPadPx = with(density) { CARD_PADDING.toPx() }

        val availableHeightDp = with(density) {
            (containerHeightPx - topInsetPx - bottomInsetPx - marginPx * 2f)
                .coerceAtLeast(160f)
                .toDp()
        }
        val minTopPx = topInsetPx + marginPx
        val maxTopPx = (containerHeightPx - bottomInsetPx - marginPx - pickerHeightPx)
            .coerceAtLeast(minTopPx)
        val clampedTopPx = (orbCenterY - headerOffsetPx).coerceIn(minTopPx, maxTopPx)

        val rawBeadY = when (focusedTarget) {
            PickerTarget.SearchConversations -> rowOffsets[SEARCH_CARD]?.let {
                clampedTopPx + cardTopPadPx + it - scrollState.value
            } ?: if (pickerHeightPx > 0) {
                clampedTopPx + pickerHeightPx - with(density) { 28.dp.toPx() }
            } else {
                orbCenterY + conversations.size * with(density) { CARD_PITCH.toPx() }
            }

            is PickerTarget.Item -> rowOffsets[focusedTarget.index]?.let {
                clampedTopPx + cardTopPadPx + it - scrollState.value
            } ?: (orbCenterY + focusedTarget.index * with(density) { CARD_PITCH.toPx() })

            PickerTarget.None -> orbCenterY
        }

        // Freeze the tracked row anchor once picker closes or morphs to the card so EdgeMorph's
        // capsule never jumps during retraction or tuck-in.
        SideEffect {
            if (isSheetOpen && !isMorphingToCard) {
                if (state.pickerBeadTargetY != rawBeadY) {
                    state.pickerBeadTargetY = rawBeadY
                }
                if (state.pickerBeadNeedsAttention != focusedNeedsAttention) {
                    state.pickerBeadNeedsAttention = focusedNeedsAttention
                }
                if (state.pickerBeadHasFocus != hasFocus) {
                    state.pickerBeadHasFocus = hasFocus
                }
            }
        }

        // More of them than fit are only to be reached by the thumb that scrubs.
        val focusedRow = when (focusedTarget) {
            is PickerTarget.Item -> focusedTarget.index
            PickerTarget.SearchConversations -> SEARCH_CARD
            PickerTarget.None -> null
        }
        LaunchedEffect(focusedRow, scrollState.maxValue) {
            val center = focusedRow?.let(rowOffsets::get) ?: return@LaunchedEffect
            if (scrollState.maxValue in 1..<Int.MAX_VALUE) {
                scrollState.animateScrollTo((center - scrollState.viewportSize / 2f).roundToInt().coerceAtLeast(0))
            }
        }

        val morphT = state.flowed.coerceIn(0f, 1f)
        val othersAlpha = if (isMorphingToCard) 1f - morphT.within(0f, 0.24f) else 1f
        if (othersAlpha > 0.005f) {
            val count = conversations.size.coerceAtLeast(1)

            /** Out of the edge, the one at the orb first. */
            fun Modifier.floating(row: Int, place: Int, isFocused: Boolean) = this
                .onGloballyPositioned { coords ->
                    val center = coords.positionInParent().y + coords.size.height / 2f
                    val prev = rowOffsets[row]
                    if (prev == null || abs(prev - center) > 0.5f) rowOffsets[row] = center
                    state.pickerCards[row] = coords.boundsInRoot()
                }
                .graphicsLayer {
                    val late = LAG * place / count
                    val out = if (isMorphingToCard) {
                        1f
                    } else {
                        // Those that are there already still swing along at the end.
                        ((bloom - late) / (1f - LAG)).coerceIn(0f, 1f) + (bloom - 1f).coerceIn(0f, 0.06f)
                    }
                    val hidden = 1f - out.coerceAtMost(1f)
                    val scale = lerp(0.8f, lerp(1f, 0.985f, tug), out)
                    scaleX = scale
                    scaleY = scale
                    transformOrigin = TransformOrigin(1f, 0.5f)
                    translationX = lerp(tug * 14.dp.toPx(), 56.dp.toPx(), hidden) +
                        // The others make room for the one that was chosen.
                        (1f - othersAlpha) * 40.dp.toPx()
                    alpha = when {
                        !isMorphingToCard -> out.coerceIn(0f, 1f)
                        isFocused -> 0f
                        else -> othersAlpha
                    }
                }

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    // The scrolling column would cut off the cards when they swing past their place.
                    .padding(start = 16.dp - CARD_PADDING, end = 72.dp - CARD_PADDING)
                    .offset { IntOffset(0, clampedTopPx.roundToInt()) }
                    .onSizeChanged { pickerHeightPx = it.height }
                    .onGloballyPositioned { state.pickerBounds = it.boundsInRoot() },
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = availableHeightDp)
                        .verticalScroll(scrollState)
                        .padding(CARD_PADDING),
                    verticalArrangement = Arrangement.spacedBy(CARD_GAP),
                ) {
                    when {
                        conversations.isEmpty() && isLoading -> FloatingCard(Modifier.floating(0, 0, false)) { PickerLoadingRow() }
                        conversations.isEmpty() -> FloatingCard(Modifier.floating(0, 0, false)) { PickerEmptyRow() }
                        else -> conversations.forEachIndexed { index, item ->
                            val isFocused = if (isMorphingToCard) {
                                index == state.selectedPickerIndex
                            } else {
                                !state.inCancelZone && focusedTarget == PickerTarget.Item(index)
                            }
                            PickerConversationCard(
                                item = item,
                                isFocused = isFocused,
                                shape = cardShape(index, conversations.size, isFocused),
                                isMoving = isSheetOpen && !isMorphingToCard,
                                modifier = Modifier.floating(index, index, isFocused),
                            )
                        }
                    }
                    SearchConversationsCard(
                        isFocused = !isMorphingToCard && !state.inCancelZone &&
                            focusedTarget == PickerTarget.SearchConversations,
                        // Not one of the group.
                        modifier = Modifier.padding(top = SEARCH_GAP - CARD_GAP).floating(SEARCH_CARD, count, false),
                    )
                }
            }
        }

        val morphRect = state.currentPickerMorphRect
        val chosen = conversations.getOrNull(state.selectedPickerIndex)
        if (isMorphingToCard && morphRect != null && chosen != null) {
            // The card that was chosen grows into that of the conversation.
            val needsAttention = chosen.needsAttention
            Surface(
                modifier = Modifier
                    .offset { IntOffset(morphRect.left.roundToInt(), morphRect.top.roundToInt()) }
                    .size(
                        width = with(density) { morphRect.width.coerceAtLeast(1f).toDp() },
                        height = with(density) { morphRect.height.coerceAtLeast(1f).toDp() },
                    ),
                shape = RoundedCornerShape(lerp(PILL_CORNER, CONVERSATION_CORNER, morphT)),
                color = lerp(
                    if (needsAttention) colors.needsYouContainer else colors.primaryContainer,
                    colors.surfaceContainerHigh,
                    morphT.within(0.05f, 0.5f),
                ),
                shadowElevation = 6.dp * morphT,
            ) {
                val textAlpha = 1f - morphT.within(0.10f, 0.42f)
                if (textAlpha > 0.005f) {
                    PickerConversation(chosen, isFocused = true, isMoving = false, Modifier.graphicsLayer { alpha = textAlpha })
                }
            }
        }
    }
}

/** Of the card at [index] of [count]. The chosen one is a pill, whatever is next to it. */
@Composable
private fun cardShape(index: Int, count: Int, isFocused: Boolean): Shape {
    val top by cornerAsState(if (isFocused) PILL_CORNER else if (index == 0) OUTER_CORNER else INNER_CORNER)
    val bottom by cornerAsState(if (isFocused) PILL_CORNER else if (index == count - 1) OUTER_CORNER else INNER_CORNER)
    return RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
}

@Composable
private fun cornerAsState(target: Dp) = animateDpAsState(target.coerceAtLeast(0.dp), CHOICE_DP, label = "pickerCorner")

/** Without a shadow, which would lie on the card above it. */
@Composable
private fun FloatingCard(
    modifier: Modifier = Modifier,
    color: Color = MaterialTheme.colorScheme.surfaceContainerHigh,
    shape: Shape = RoundedCornerShape(OUTER_CORNER),
    content: @Composable () -> Unit,
) = Surface(modifier.fillMaxWidth(), shape = shape, color = color, content = content)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SearchConversationsCard(isFocused: Boolean, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val container by animateColorAsState(
        targetValue = if (isFocused) colors.primaryContainer else colors.surfaceContainerHigh,
        animationSpec = motion.fastEffectsSpec(),
        label = "searchConversationsBg",
    )
    val content by animateColorAsState(
        targetValue = if (isFocused) colors.onPrimaryContainer else colors.onSurface,
        animationSpec = motion.fastEffectsSpec(),
        label = "searchConversationsFg",
    )
    FloatingCard(modifier, container, CircleShape) {
        Row(
            modifier = Modifier.heightIn(min = 48.dp).padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(Icons.Rounded.Search, contentDescription = null, Modifier.size(20.dp), tint = content)
            Text(
                text = SharedCopy.shared.list.search,
                style = MaterialTheme.typography.titleSmall,
                color = content,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

private val PickerConversation.needsAttention: Boolean
    get() = hasPendingQuestion || status == TurnStatus.NEEDS_ATTENTION

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PickerConversationCard(
    item: PickerConversation,
    isFocused: Boolean,
    shape: Shape,
    isMoving: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val container by animateColorAsState(
        targetValue = when {
            isFocused && item.needsAttention -> colors.needsYouContainer
            isFocused -> colors.primaryContainer
            else -> colors.surfaceContainerHigh
        },
        animationSpec = MaterialTheme.motionScheme.fastEffectsSpec(),
        label = "pickerCardBg",
    )
    FloatingCard(modifier, container, shape) { PickerConversation(item, isFocused, isMoving) }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PickerConversation(
    item: PickerConversation,
    isFocused: Boolean,
    isMoving: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val type = MaterialTheme.typography
    val onContainer = if (item.needsAttention) colors.onNeedsYouContainer else colors.onPrimaryContainer
    val title by animateColorAsState(
        targetValue = if (isFocused) onContainer else colors.onSurface,
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerCardTitle",
    )
    val text by animateColorAsState(
        targetValue = if (isFocused) onContainer.copy(alpha = 0.84f) else colors.onSurfaceVariant,
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerCardText",
    )
    val inset by animateDpAsState(if (isFocused) 15.dp else 12.dp, CHOICE_DP, label = "pickerCardInset")
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = inset.coerceAtLeast(0.dp)),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        PickerMark(item, isFocused, isMoving, Modifier.padding(top = 1.dp).size(MARK))
        Column(Modifier.weight(1f).animateContentSize(CHOICE_SIZE)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = item.title,
                    style = type.titleSmall,
                    color = title,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).alignByBaseline(),
                )
                if (item.ageOrElapsed.isNotBlank()) {
                    Text(item.ageOrElapsed, Modifier.alignByBaseline(), text, style = type.labelSmall, maxLines = 1)
                }
            }
            if (item.subtitle.isNotBlank()) {
                Text(
                    text = item.subtitle,
                    style = type.bodySmall,
                    color = if (item.isFailed && !isFocused) colors.error else text,
                    maxLines = if (isFocused) 3 else 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** The marks of the list in the app. What is over has none, so that what is not stands out. */
@Composable
private fun PickerMark(item: PickerConversation, isFocused: Boolean, isMoving: Boolean, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val grown by animateFloatAsState(if (isFocused) 36f / 32f else 1f, CHOICE, label = "pickerMark")
    Box(modifier.graphicsLayer { scaleX = grown; scaleY = grown }, Alignment.Center) {
        when {
            item.needsAttention || item.isActive -> ConversationMark(
                phase = when {
                    item.needsAttention -> ConversationPhase.ASKS
                    item.status == TurnStatus.QUEUED -> ConversationPhase.WAITS
                    else -> ConversationPhase.RUNS
                },
                isOpen = isFocused,
                step = item.subtitle,
                seed = item.conversationId.toInt() and Int.MAX_VALUE,
                isVisible = isMoving,
                modifier = Modifier.fillMaxSize(),
                askSize = MARK,
            )
            item.isFailed -> FailedMark(
                Modifier.size(24.dp),
                tint = if (isFocused) colors.onPrimaryContainer else colors.error,
            )
            item.isUnseen -> UnseenDot()
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PickerLoadingRow() {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        LoadingIndicator(modifier = Modifier.size(28.dp))
        Text(
            text = SharedCopy.shared.list.loading,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun PickerEmptyRow() {
    Text(
        text = SharedCopy.shared.empty.conversations,
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 14.dp),
    )
}

/** Of the card for the search, where the others have their index. */
internal const val SEARCH_CARD = -1
private const val PICKER_OPEN_DELAY_MS = 45L
private const val PICKER_CLOSE_MS = 105

/** How much of the time is between the first and the last card. */
private const val LAG = 0.4f

/** How the chosen one grows out of its group. */
private val CHOICE = spring<Float>(dampingRatio = 0.8f, stiffness = 380f)
private val CHOICE_DP = spring<Dp>(dampingRatio = 0.8f, stiffness = 380f)
private val CHOICE_SIZE = spring<IntSize>(dampingRatio = 0.8f, stiffness = 380f)
private val MARK = 32.dp

/** Half of the height of a card with one line, so that it is round at its ends. */
private val PILL_CORNER = 29.dp

/** Where the group ends, and where one card is next to another. */
private val OUTER_CORNER = 24.dp
private val INNER_CORNER = 4.dp
private val CONVERSATION_CORNER = 28.dp
private val CARD_GAP = 2.dp
private val SEARCH_GAP = 8.dp

/** Around all of them. */
private val CARD_PADDING = 8.dp

/** From one card to the next, until they are measured. */
private val CARD_PITCH = 60.dp

/** Aligns the first conversation beside the orb's resting center. */
private val HEADER_ALIGN_OFFSET = 40.dp
private val VERTICAL_MARGIN = 12.dp
