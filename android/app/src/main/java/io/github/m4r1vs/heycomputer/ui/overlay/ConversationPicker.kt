package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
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
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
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
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Floating conversation picker that blooms leftward from the side-key orb while the user scrubs
 * vertically along the right thumb lane. Driven purely by [EdgeMorphState] so a single continuous
 * thumb gesture selects a thread, jumps to all conversations, or slides back to the edge to cancel.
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
    val bloom by animateFloatAsState(
        targetValue = if (state.pickerEngaged) 1f else 0f,
        animationSpec = when {
            state.pickerEngaged -> spring(dampingRatio = 0.72f, stiffness = 420f)
            state.leftViaPicker -> tween(durationMillis = 100, easing = FastOutSlowInEasing)
            else -> spring(dampingRatio = 0.90f, stiffness = 580f)
        },
        label = "conversationPickerBloom",
    )

    if (!state.pickerEngaged && !isMorphingToCard && bloom <= 0.005f) return

    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val density = LocalDensity.current
    val scrollState = rememberScrollState()
    val rowOffsets = remember { mutableStateMapOf<Int, Float>() }
    var pickerHeightPx by remember { mutableIntStateOf(0) }

    val focusedTarget = state.pickerTarget
    val focusedConversation = (focusedTarget as? PickerTarget.Item)?.let { conversations.getOrNull(it.index) }
    val focusedNeedsAttention = focusedConversation != null &&
        (focusedConversation.hasPendingQuestion || focusedConversation.status == TurnStatus.NEEDS_ATTENTION)

    // Choose a bright accent on the dark capsule body, matching EdgeMorph's high-contrast cue.
    val primaryGlow = if (colors.primary.luminance() > 0.35f) colors.primary else colors.inversePrimary
    val beadAccent by animateColorAsState(
        targetValue = when {
            state.inCancelZone || focusedTarget == PickerTarget.None -> colors.onSurfaceVariant
            focusedNeedsAttention -> colors.tertiary
            else -> primaryGlow
        },
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerBeadAccent",
    )
    val focusIntensity by animateFloatAsState(
        targetValue = if (focusedTarget != PickerTarget.None && !state.inCancelZone) 1f else 0f,
        animationSpec = motion.fastEffectsSpec(),
        label = "pickerBeadFocus",
    )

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
            PickerTarget.AllConversations -> rowOffsets[ALL_ROW_KEY]?.let {
                clampedTopPx + cardTopPadPx + it - scrollState.value
            } ?: (clampedTopPx + with(density) { 28.dp.toPx() })

            is PickerTarget.Item -> rowOffsets[focusedTarget.index]?.let {
                clampedTopPx + cardTopPadPx + it - scrollState.value
            } ?: (orbCenterY + focusedTarget.index * with(density) { 48.dp.toPx() })

            PickerTarget.None -> orbCenterY
        }
        val cancel = state.cancelProgress.coerceIn(0f, 1f)
        val beadY by animateFloatAsState(
            targetValue = lerp(rawBeadY, orbCenterY, cancel),
            animationSpec = spring(dampingRatio = 0.70f, stiffness = 460f),
            label = "pickerThumbBeadY",
        )

        val morphT = state.flowed.coerceIn(0f, 1f)
        val morphRect = state.currentPickerMorphRect

        // Floating liquid thumb-bead in the unobstructed right lane; morphs from the resting orb
        // into a sleek vertical capsule, tucks into the card edge during selection morph, or swells
        // back toward the edge as cancelProgress rises.
        Canvas(Modifier.fillMaxSize()) {
            val beadTuckFade = if (isMorphingToCard) 1f - morphT.within(0f, 0.28f) else 1f
            val clampedBloom = if (isMorphingToCard) 1f else bloom.coerceIn(0f, 1f)
            val capsuleT = if (isMorphingToCard) 1f else (clampedBloom * (1f - cancel)).coerceIn(0f, 1f)
            val beadAlpha = clampedBloom * (1f - cancel * 0.72f) * beadTuckFade
            if (beadAlpha <= 0.005f) return@Canvas

            val orbDiameter = (ORB_RADIUS * 2).toPx()
            val shrink = if (isMorphingToCard) lerp(1f, 0.65f, morphT.within(0f, 0.28f)) else 1f
            val width = lerp(orbDiameter, BEAD_WIDTH.toPx(), capsuleT) * shrink
            val height = lerp(orbDiameter, BEAD_HEIGHT.toPx(), capsuleT) * shrink
            val restLaneX = lerp(size.width - ORB_REST.toPx(), size.width - BEAD_LANE_CENTER_END.toPx(), capsuleT)
            val centerX = if (isMorphingToCard && morphRect != null) {
                lerp(restLaneX, (morphRect.right - width / 2f).coerceAtMost(size.width - 12.dp.toPx()), morphT.within(0f, 0.28f))
            } else {
                restLaneX
            }
            val centerY = if (isMorphingToCard) beadY else lerp(orbCenterY, beadY, clampedBloom)
            val radius = minOf(width, height) / 2f

            val glowPad = 5.dp.toPx() * capsuleT
            val glowAlpha = 0.30f * focusIntensity * capsuleT * beadAlpha
            if (glowAlpha > 0.005f) {
                drawRoundRect(
                    color = beadAccent,
                    topLeft = Offset(centerX - width / 2f - glowPad, centerY - height / 2f - glowPad),
                    size = Size(width + glowPad * 2f, height + glowPad * 2f),
                    cornerRadius = CornerRadius(radius + glowPad, radius + glowPad),
                    alpha = glowAlpha,
                )
            }

            drawRoundRect(
                color = Color.Black,
                topLeft = Offset(centerX - width / 2f, centerY - height / 2f),
                size = Size(width, height),
                cornerRadius = CornerRadius(radius, radius),
                alpha = beadAlpha,
            )

            val coreAlpha = (0.50f + 0.50f * focusIntensity) * capsuleT * beadAlpha
            if (coreAlpha > 0.005f) {
                val coreW = 4.dp.toPx()
                val coreH = 18.dp.toPx()
                drawRoundRect(
                    color = beadAccent,
                    topLeft = Offset(centerX - coreW / 2f, centerY - coreH / 2f),
                    size = Size(coreW, coreH),
                    cornerRadius = CornerRadius(coreW / 2f, coreW / 2f),
                    alpha = coreAlpha,
                )
            }
        }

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
                        AllConversationsRow(
                            isFocused = false,
                            modifier = Modifier.graphicsLayer { alpha = unfocusedAlpha },
                        )

                        HorizontalDivider(
                            modifier = Modifier
                                .padding(horizontal = 10.dp, vertical = 4.dp)
                                .graphicsLayer { alpha = unfocusedAlpha },
                            thickness = Dp.Hairline,
                            color = colors.outlineVariant.copy(alpha = 0.30f),
                        )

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
                        val scale = lerp(0.78f, 1f, clampedBloom) * lerp(1f, 0.88f, cancel)
                        scaleX = scale
                        scaleY = scale
                        transformOrigin = TransformOrigin(1f, anchorFraction)
                        translationX = (1f - clampedBloom.coerceAtMost(1f)) * 32.dp.toPx() +
                            lerp(0f, 22.dp.toPx(), cancel)
                        alpha = clampedBloom.coerceIn(0f, 1f) * lerp(1f, 0.35f, cancel)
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
                        AllConversationsRow(
                            isFocused = !state.inCancelZone && focusedTarget == PickerTarget.AllConversations,
                            modifier = Modifier.onGloballyPositioned { coords ->
                                val center = coords.positionInParent().y + coords.size.height / 2f
                                val prev = rowOffsets[ALL_ROW_KEY]
                                if (prev == null || abs(prev - center) > 0.5f) {
                                    rowOffsets[ALL_ROW_KEY] = center
                                }
                            },
                        )

                        HorizontalDivider(
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                            thickness = Dp.Hairline,
                            color = colors.outlineVariant.copy(alpha = 0.30f),
                        )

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
                    }
                }
            }
        }

        // Unmistakable cancel cue when the thumb slides back to the right edge.
        AnimatedVisibility(
            visible = state.pickerEngaged && state.inCancelZone,
            enter = fadeIn(motion.fastEffectsSpec()) +
                scaleIn(motion.fastSpatialSpec(), initialScale = 0.90f),
            exit = fadeOut(motion.fastEffectsSpec()) +
                scaleOut(motion.fastSpatialSpec(), targetScale = 0.90f),
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .windowInsetsPadding(WindowInsets.navigationBars)
                .padding(bottom = 88.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = colors.surfaceContainerHighest,
                shadowElevation = 6.dp,
                border = BorderStroke(1.dp, colors.outlineVariant.copy(alpha = 0.35f)),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 9.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Mic,
                        contentDescription = null,
                        tint = colors.primary,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = "Release to return",
                        style = MaterialTheme.typography.labelLarge,
                        color = colors.onSurface,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun AllConversationsRow(
    isFocused: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val containerColor by animateColorAsState(
        targetValue = if (isFocused) colors.primaryContainer else Color.Transparent,
        animationSpec = motion.fastEffectsSpec(),
        label = "allConversationsBg",
    )
    val contentColor by animateColorAsState(
        targetValue = if (isFocused) colors.onPrimaryContainer else colors.onSurface,
        animationSpec = motion.fastEffectsSpec(),
        label = "allConversationsFg",
    )
    val scale by animateFloatAsState(
        targetValue = if (isFocused) FOCUSED_ROW_SCALE else 1f,
        animationSpec = motion.fastSpatialSpec(),
        label = "allConversationsScale",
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
        ) {
            Text(
                text = "All conversations",
                style = MaterialTheme.typography.titleSmall.copy(
                    fontFamily = Reforma1969FontFamily,
                    fontWeight = if (isFocused) FontWeight.Bold else FontWeight.SemiBold,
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
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .background(dotColor, CircleShape),
                )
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
                    modifier = Modifier.padding(start = 18.dp, top = 4.dp),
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
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text(
            text = "No conversations yet",
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Text(
            text = "Scrub up or flick left to open app",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

private const val ALL_ROW_KEY = -1
private const val FOCUSED_ROW_SCALE = 1.015f

/** Aligns the first conversation row beside the orb while keeping "All conversations" just above. */
private val HEADER_ALIGN_OFFSET = 56.dp
private val VERTICAL_MARGIN = 12.dp
private val BEAD_WIDTH = 18.dp
private val BEAD_HEIGHT = 44.dp
private val BEAD_LANE_CENTER_END = 36.dp
