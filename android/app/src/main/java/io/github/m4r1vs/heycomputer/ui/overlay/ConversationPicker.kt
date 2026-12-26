package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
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
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.lerp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.assistant.PickerConversation
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * Floating conversation picker that blooms leftward from the side-key orb while the user scrubs
 * vertically along the right thumb lane. Driven purely by [EdgeMorphState] so a single continuous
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
        (focusedConversation.hasPendingQuestion || focusedConversation.status == TurnStatus.NEEDS_ATTENTION)
    val hasFocus = focusedTarget != PickerTarget.None && !state.inCancelZone

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        val orbCenterY = with(density) { orbCenterDp(maxWidth, maxHeight).toPx() }
        val topInsetPx = WindowInsets.statusBars.getTop(density)
        val bottomInsetPx = WindowInsets.navigationBars.getBottom(density)
        val marginPx = with(density) { VERTICAL_MARGIN.toPx() }
        val containerHeightPx = with(density) { maxHeight.toPx() }
        val headerOffsetPx = with(density) { HEADER_ALIGN_OFFSET.toPx() }
        val cardTopPadPx = with(density) { 8.dp.toPx() }

        val availableHeightDp = with(density) {
            (containerHeightPx - topInsetPx - bottomInsetPx - marginPx * 2f)
                .coerceAtLeast(160f)
                .toDp()
        }
        val minTopPx = topInsetPx + marginPx
        val maxTopPx = (containerHeightPx - bottomInsetPx - marginPx - pickerHeightPx)
            .coerceAtLeast(minTopPx)
        val clampedTopPx = (orbCenterY - headerOffsetPx).coerceIn(minTopPx, maxTopPx)
        val anchorFraction = if (pickerHeightPx > 0) {
            ((orbCenterY - clampedTopPx) / pickerHeightPx).coerceIn(0.12f, 0.88f)
        } else {
            0.22f
        }

        val rawBeadY = when (focusedTarget) {
            PickerTarget.SearchConversations -> rowOffsets[SEARCH_ROW_KEY]?.let {
                clampedTopPx + cardTopPadPx + it - scrollState.value
            } ?: if (pickerHeightPx > 0) {
                clampedTopPx + pickerHeightPx - with(density) { 28.dp.toPx() }
            } else {
                orbCenterY + conversations.size * with(density) { 48.dp.toPx() }
            }

            is PickerTarget.Item -> rowOffsets[focusedTarget.index]?.let {
                clampedTopPx + cardTopPadPx + it - scrollState.value
            } ?: (orbCenterY + focusedTarget.index * with(density) { 48.dp.toPx() })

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

        val morphT = state.flowed.coerceIn(0f, 1f)
        val morphRect = state.currentPickerMorphRect

        if (isMorphingToCard && morphRect != null) {
            // Single shared card shell morphing smoothly from the floating picker bounds straight
            // into the overlay conversation card bounds while picker rows dissolve out.
            val widthDp = with(density) { morphRect.width.coerceAtLeast(1f).toDp() }
            val heightDp = with(density) { morphRect.height.coerceAtLeast(1f).toDp() }
            val borderAlpha = 0.35f * (1f - morphT.within(0f, 0.45f))
            val unfocusedAlpha = 1f - morphT.within(0f, 0.24f)
            val selectedAlpha = 1f - morphT.within(0.10f, 0.42f)
            val selectedLiftPx = with(density) { (-10.dp).toPx() } * morphT.within(0f, 0.42f)

            Surface(
                modifier = Modifier
                    .offset { IntOffset(morphRect.left.roundToInt(), morphRect.top.roundToInt()) }
                    .size(width = widthDp, height = heightDp),
                shape = ShapeDefaults.ExtraLarge,
                color = colors.surfaceContainerHigh,
                shadowElevation = lerp(8.dp, 6.dp, morphT),
                border = if (borderAlpha > 0.005f) {
                    BorderStroke(1.dp, colors.outlineVariant.copy(alpha = borderAlpha))
                } else {
                    null
                },
            ) {
                if (selectedAlpha > 0.005f) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 8.dp, vertical = 8.dp),
                    ) {
                        conversations.forEachIndexed { index, item ->
                            val isSelected = index == state.selectedPickerIndex
                            PickerConversationRow(
                                item = item,
                                isFocused = isSelected,
                                modifier = Modifier.graphicsLayer {
                                    alpha = if (isSelected) selectedAlpha else unfocusedAlpha
                                    if (isSelected) translationY = selectedLiftPx
                                },
                            )
                        }

                        HorizontalDivider(
                            modifier = Modifier
                                .padding(horizontal = 10.dp, vertical = 4.dp)
                                .graphicsLayer { alpha = unfocusedAlpha },
                            thickness = Dp.Hairline,
                            color = colors.outlineVariant.copy(alpha = 0.30f),
                        )

                        SearchConversationsRow(
                            isFocused = false,
                            modifier = Modifier.graphicsLayer { alpha = unfocusedAlpha },
                        )
                    }
                }
            }
        } else {
            // Main floating conversation sheet positioned beside the right thumb lane.
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 16.dp, end = 72.dp)
                    .offset { IntOffset(0, clampedTopPx.roundToInt()) }
                    .onSizeChanged { pickerHeightPx = it.height }
                    .onGloballyPositioned { state.pickerBounds = it.boundsInRoot() }
                    .graphicsLayer {
                        val clampedBloom = bloom.coerceIn(0f, 1.06f)
                        val collapseT = 1f - clampedBloom.coerceAtMost(1f)
                        val openScale = lerp(1f, 0.985f, tug)
                        val scale = lerp(0.72f, openScale, clampedBloom)
                        scaleX = scale
                        scaleY = scale
                        transformOrigin = TransformOrigin(1f, anchorFraction)
                        translationX = lerp(tug * 14.dp.toPx(), 42.dp.toPx(), collapseT)
                        alpha = clampedBloom.coerceIn(0f, 1f)
                        compositingStrategy = CompositingStrategy.ModulateAlpha
                    },
            ) {
                Surface(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = availableHeightDp),
                    shape = ShapeDefaults.ExtraLarge,
                    color = colors.surfaceContainerHigh,
                    shadowElevation = 8.dp,
                    border = BorderStroke(1.dp, colors.outlineVariant.copy(alpha = 0.35f)),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .verticalScroll(scrollState)
                            .padding(horizontal = 8.dp, vertical = 8.dp),
                    ) {
                        when {
                            conversations.isEmpty() && isLoading -> PickerLoadingRow()
                            conversations.isEmpty() -> PickerEmptyRow()
                            else -> {
                                conversations.forEachIndexed { index, item ->
                                    PickerConversationRow(
                                        item = item,
                                        isFocused = !state.inCancelZone &&
                                            focusedTarget == PickerTarget.Item(index),
                                        modifier = Modifier.onGloballyPositioned { coords ->
                                            val center = coords.positionInParent().y + coords.size.height / 2f
                                            val prev = rowOffsets[index]
                                            if (prev == null || abs(prev - center) > 0.5f) {
                                                rowOffsets[index] = center
                                            }
                                        },
                                    )
                                }
                            }
                        }

                        HorizontalDivider(
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                            thickness = Dp.Hairline,
                            color = colors.outlineVariant.copy(alpha = 0.30f),
                        )

                        SearchConversationsRow(
                            isFocused = !state.inCancelZone && focusedTarget == PickerTarget.SearchConversations,
                            modifier = Modifier.onGloballyPositioned { coords ->
                                val center = coords.positionInParent().y + coords.size.height / 2f
                                val prev = rowOffsets[SEARCH_ROW_KEY]
                                if (prev == null || abs(prev - center) > 0.5f) {
                                    rowOffsets[SEARCH_ROW_KEY] = center
                                }
                            },
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SearchConversationsRow(
    isFocused: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val containerColor by animateColorAsState(
        targetValue = if (isFocused) colors.primaryContainer else Color.Transparent,
        animationSpec = motion.fastEffectsSpec(),
        label = "searchConversationsBg",
    )
    val contentColor by animateColorAsState(
        targetValue = if (isFocused) colors.onPrimaryContainer else colors.onSurface,
        animationSpec = motion.fastEffectsSpec(),
        label = "searchConversationsFg",
    )
    val iconColor by animateColorAsState(
        targetValue = if (isFocused) colors.onPrimaryContainer else colors.onSurfaceVariant,
        animationSpec = motion.fastEffectsSpec(),
        label = "searchConversationsIcon",
    )
    val scale by animateFloatAsState(
        targetValue = if (isFocused) FOCUSED_ROW_SCALE else 1f,
        animationSpec = motion.fastSpatialSpec(),
        label = "searchConversationsScale",
    )

    Surface(
        modifier = modifier
            .fillMaxWidth()
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        shape = ShapeDefaults.Large,
        color = containerColor,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.Search,
                contentDescription = null,
                tint = iconColor,
                modifier = Modifier.size(16.dp),
            )
            Text(
                text = "Search conversations",
                style = MaterialTheme.typography.titleSmall.copy(
                    fontWeight = if (isFocused) FontWeight.SemiBold else FontWeight.Medium,
                ),
                color = contentColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PickerConversationRow(
    item: PickerConversation,
    isFocused: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val needsAttention = item.hasPendingQuestion || item.status == TurnStatus.NEEDS_ATTENTION

    val containerColor by animateColorAsState(
        targetValue = when {
            isFocused && needsAttention -> colors.tertiaryContainer
            isFocused -> colors.primaryContainer
            else -> Color.Transparent
        },
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerRowBg",
    )
    val titleColor by animateColorAsState(
        targetValue = when {
            isFocused && needsAttention -> colors.onTertiaryContainer
            isFocused -> colors.onPrimaryContainer
            else -> colors.onSurface
        },
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerRowTitle",
    )
    val metaColor by animateColorAsState(
        targetValue = when {
            isFocused && needsAttention -> colors.onTertiaryContainer.copy(alpha = 0.84f)
            isFocused -> colors.onPrimaryContainer.copy(alpha = 0.84f)
            else -> colors.onSurfaceVariant
        },
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerRowMeta",
    )
    val scale by animateFloatAsState(
        targetValue = if (isFocused) FOCUSED_ROW_SCALE else 1f,
        animationSpec = motion.fastSpatialSpec(),
        label = "pickerRowScale",
    )

    val dotColor = when {
        isFocused && needsAttention -> colors.onTertiaryContainer
        isFocused -> colors.onPrimaryContainer
        needsAttention -> colors.tertiary
        item.isActive && item.status == TurnStatus.RUNNING -> colors.primary
        item.errorPreview != null -> colors.error
        else -> colors.onSurfaceVariant.copy(alpha = 0.40f)
    }

    Surface(
        modifier = modifier
            .fillMaxWidth()
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        shape = ShapeDefaults.Large,
        color = containerColor,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 9.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Box(
                    modifier = Modifier.size(16.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .background(dotColor, CircleShape),
                    )
                }
                Text(
                    text = item.title,
                    style = MaterialTheme.typography.titleSmall.copy(
                        fontWeight = if (isFocused) FontWeight.SemiBold else FontWeight.Medium,
                    ),
                    color = titleColor,
                    maxLines = if (isFocused) 2 else 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (item.hasPendingQuestion) {
                    Surface(
                        shape = CircleShape,
                        color = if (isFocused) {
                            colors.onTertiaryContainer.copy(alpha = 0.14f)
                        } else {
                            colors.tertiaryContainer
                        },
                    ) {
                        Text(
                            text = "Reply?",
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = colors.onTertiaryContainer,
                            maxLines = 1,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                        )
                    }
                } else if (item.ageOrElapsed.isNotBlank()) {
                    Text(
                        text = item.ageOrElapsed,
                        style = MaterialTheme.typography.labelSmall,
                        color = metaColor,
                        maxLines = 1,
                    )
                }
            }

            AnimatedVisibility(
                visible = isFocused && item.subtitle.isNotBlank(),
                enter = fadeIn(motion.fastEffectsSpec()) + expandVertically(motion.fastSpatialSpec()),
                exit = fadeOut(motion.fastEffectsSpec()) + shrinkVertically(motion.fastSpatialSpec()),
            ) {
                Text(
                    text = item.subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = metaColor,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(start = 24.dp, top = 4.dp),
                )
            }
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
            text = "Loading conversations…",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun PickerEmptyRow() {
    Text(
        text = "No conversations yet",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 14.dp),
    )
}

private const val SEARCH_ROW_KEY = -1
private const val FOCUSED_ROW_SCALE = 1.015f
private const val PICKER_OPEN_DELAY_MS = 45L
private const val PICKER_CLOSE_MS = 105

/** Aligns the first conversation row beside the orb's resting center. */
private val HEADER_ALIGN_OFFSET = 28.dp
private val VERTICAL_MARGIN = 12.dp
