package io.github.m4r1vs.heycomputer.ui.main

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.collectIsDraggedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.Text
import androidx.compose.material3.ToggleButton
import androidx.compose.material3.ToggleButtonShapes
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.material3.TopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * The head of the conversations: their title with the [summary] below it, which shrinks into the row of icons when
 * the list scrolls, and the search that grows out of its icon.
 *
 * One number says how far the search is open ([ConversationsBarState.progress]). A spring drives it after a tap,
 * the finger during a back gesture. The bounds of the bar and everything that makes room for it are computed from
 * that number while laying out and drawing. So the bar can be stopped, held and reversed anywhere, and it is one
 * text field from beginning to end.
 *
 * It is made for the `topBar` of a Scaffold and keeps to the contract of Material's own bars: [scrollBehavior]
 * says how far it is collapsed, and the bar says how far it can. [SearchedList] ties the list below to it.
 *
 * @param hasTitle false where something else is the headline of the screen: two of them would compete. The icons
 * stay, and the room of the title goes to what is below.
 * @param isLoading while the server is searching. A pause between two letters is not to end it.
 * @param filters those that would find something, from [ConversationFilter.offered]. Without any the list moves up.
 * @param isActive false while something else covers the screen. The back gesture is then not for the search.
 * @param summary one line in the text style and the color that are set for it.
 * @param onShowQuestion what a tap on the summary does, or null if there is nothing to show.
 * @param connection a badge beside the icons, or nothing.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun ConversationsBar(
    state: ConversationsBarState,
    scrollBehavior: TopAppBarScrollBehavior,
    hasTitle: Boolean,
    isLoading: Boolean,
    filters: List<ConversationFilter>,
    canSearch: Boolean,
    isActive: Boolean,
    onOpenSetup: () -> Unit,
    modifier: Modifier = Modifier,
    connection: @Composable () -> Unit = {},
    onShowQuestion: (() -> Unit)? = null,
    summary: @Composable () -> Unit,
) {
    val keyboard = LocalSoftwareKeyboardController.current
    val focusManager = LocalFocusManager.current
    val window = LocalWindowInfo.current
    val motion = MaterialTheme.motionScheme
    val type = MaterialTheme.typography
    val scope = rememberCoroutineScope()
    val scroll = scrollBehavior.state

    LaunchedEffect(state, state.isSearching) {
        val velocity = if (state.releaseVelocity != 0f) state.releaseVelocity else state.growth.velocity
        when {
            state.isRequested -> state.growth.snapTo(1f)
            // It changes the whole screen, and the keyboard comes up with it.
            state.isSearching -> state.growth.animateTo(1f, motion.slowSpatialSpec(), velocity)
            // A bar that was never open leaves the keyboard to the others.
            state.wasOpen -> {
                keyboard?.hide()
                focusManager.clearFocus()
                state.growth.animateTo(0f, motion.defaultSpatialSpec(), velocity)
                state.reset()
                state.wasOpen = false
            }
        }
    }
    LaunchedEffect(state, state.isRequested) {
        if (!state.isRequested) return@LaunchedEffect
        // The field takes the focus only when it is attached.
        withFrameNanos {}
        state.growth.snapTo(1f)
        state.focus.requestFocus()
        // A window that is still opening, or that the overlay covers, is not given the keyboard.
        snapshotFlow { window.isWindowFocused }.first { it }
        keyboard?.show()
        state.isRequested = false
    }

    // The keyboard is the first thing that back closes. It asks for that itself, but whoever asked last is served
    // first, and this handler asks again each time that something which covered the screen goes away.
    PredictiveBackHandler(enabled = isActive && state.isSearching && !WindowInsets.isImeVisible) { events ->
        val start = state.growth.value
        var last = start
        var lastNanos = 0L
        var velocity = 0f
        try {
            events.collect { event ->
                val value = start * (1f - PULL * BackGesture.transform(event.progress))
                val now = System.nanoTime()
                if (lastNanos != 0L && now > lastNanos) velocity = (value - last) * 1e9f / (now - lastNanos)
                last = value
                lastNanos = now
                state.growth.snapTo(value)
            }
            state.close(velocity.coerceIn(-MAX_VELOCITY, 0f))
        } catch (e: CancellationException) {
            // This coroutine is cancelled as well, so the way back needs another one.
            scope.launch { state.growth.animateTo(1f, motion.defaultSpatialSpec()) }
            throw e
        }
    }

    val filterRoom by animateFloatAsState(
        if (filters.isEmpty()) 0f else 1f,
        motion.defaultSpatialSpec(),
        label = "filterRoom",
    )
    val titleRoomPart by animateFloatAsState(
        if (hasTitle) 1f else 0f,
        motion.defaultSpatialSpec(),
        label = "titleRoom",
    )
    val titleAlpha by animateFloatAsState(
        if (hasTitle) 1f else 0f,
        motion.defaultEffectsSpec(),
        label = "titleAlpha",
    )
    val background = MaterialTheme.colorScheme.background
    val smallTitle = type.headlineSmall.fontSize.value / type.displaySmall.fontSize.value
    val smallSummary = type.labelMedium.fontSize.value / type.titleMedium.fontSize.value

    Layout(
        modifier = modifier
            .fillMaxWidth()
            .semantics { isTraversalGroup = true }
            // Rows that scroll below it cannot be tapped through it.
            .pointerInput(Unit) {}
            .draggable(
                orientation = Orientation.Vertical,
                state = rememberDraggableState { scroll.heightOffset += it },
                onDragStopped = {
                    val isMostlyGone = scroll.heightOffset < scroll.heightOffsetLimit / 2
                    scroll.moveTo(if (isMostlyGone) scroll.heightOffsetLimit else 0f, motion.defaultSpatialSpec())
                },
            )
            .drawBehind {
                drawRect(background)
                // What scrolls below it fades out. The first row of a list at its top is not below it.
                val fade = FADE.toPx()
                drawRect(
                    Brush.verticalGradient(listOf(background, Color.Transparent), size.height, size.height + fade),
                    topLeft = Offset(0f, size.height),
                    size = size.copy(height = fade),
                    alpha = (-scroll.contentOffset / fade).coerceIn(0f, 1f),
                )
            }
            .statusBarsPadding(),
        content = {
            Text(
                text = SharedCopy.shared.sections.conversations,
                style = type.displaySmall,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Visible,
                // It is read first, although the icons are higher up.
                modifier = if (hasTitle) {
                    Modifier.semantics {
                        heading()
                        traversalIndex = -2f
                    }
                } else {
                    Modifier.clearAndSetSemantics {}
                },
            )
            Box(
                Modifier
                    .clipToBounds()
                    .semantics {
                        isTraversalGroup = true
                        traversalIndex = -1f
                    },
            ) {
                CompositionLocalProvider(LocalContentColor provides MaterialTheme.colorScheme.onSurfaceVariant) {
                    ProvideTextStyle(type.titleMedium, summary)
                }
            }
            Filters(state, filters)
            // Not in the summary itself: that is scaled, and so low that a finger would miss it.
            Box(
                if (onShowQuestion == null) {
                    Modifier
                } else {
                    Modifier
                        // It lies over words: a ripple would draw a box around them.
                        .clickable(
                            interactionSource = null,
                            indication = null,
                            role = Role.Button,
                            onClick = onShowQuestion,
                        )
                        .semantics {
                            contentDescription = "Show the question"
                            traversalIndex = -1f
                        }
                },
            )
            Box { connection() }
            Box {
                IconButton(onClick = onOpenSetup) {
                    Icon(
                        Icons.Rounded.Settings,
                        contentDescription = "Setup",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Box {
                if (canSearch) {
                    SearchField(
                        state = state,
                        isLoading = isLoading && state.isSearching && isActive,
                        onOpen = {
                            state.open()
                            // Not only when the bar has grown: the first letter may come before.
                            state.focus.requestFocus()
                            keyboard?.show()
                        },
                        onClose = state::close,
                    )
                }
            }
        },
    ) { (titleText, summaryText, filterGroup, summaryTarget, badge, settings, search), constraints ->
        val width = constraints.maxWidth
        val row = BAR_ROW.roundToPx()
        val side = SIDE.roundToPx()
        val loose = Constraints(maxWidth = (width - 2 * side).coerceAtLeast(0))
        val progress = state.progress

        val title = titleText.measure(loose)
        val setup = settings.measure(Constraints(maxWidth = width))
        val searchRow = search.measure(Constraints.fixedWidth(width).copy(maxHeight = row))
        val iconsLeft = width - (BAR_END + BAR_BUTTON * (if (canSearch) 2 else 1)).roundToPx()
        val problem = badge.measure(Constraints(maxWidth = (iconsLeft - side).coerceAtLeast(0) / 2, maxHeight = row))
        val problemLeft = iconsLeft - problem.width

        // The summary is measured before the bar knows how far it is collapsed, as its height decides on that.
        val summaryHeight = summaryText.maxIntrinsicHeight(loose.maxWidth)
        val titleRoom = (title.height + summaryHeight + HEADER_BOTTOM.toPx()) * titleRoomPart.coerceAtLeast(0f)
        val room = headerRoom(progress, titleRoom, filterRoom)
        // A filter that is on stays in sight. Without it nobody would know why the list is that short.
        val canLeave = if (state.filter == null) room else 0f
        if (scroll.heightOffsetLimit != -canLeave) scroll.heightOffsetLimit = -canLeave
        val offset = scroll.heightOffset.coerceIn(-canLeave, 0f)
        val collapsed = if (room > 0f) -offset / room else 0f

        // In the row it ends before the icons. A large font makes it too long there: it gets smaller, as a count
        // that is cut off is worse than a small one.
        val summaryLength = summaryText.maxIntrinsicWidth(summaryHeight).toFloat()
        val roomInRow = (problemLeft - side - 8.dp.toPx()).coerceAtLeast(0f)
        val largeScale = fittingScale(1f, summaryLength, loose.maxWidth.toFloat())
        val rowScale = fittingScale(smallSummary, summaryLength, roomInRow)
        val summaryScale = lerp(largeScale, rowScale, collapsed)
        val summaryRoom = lerp(loose.maxWidth.toFloat(), roomInRow, collapsed) / summaryScale
        val count = summaryText.measure(Constraints(maxWidth = summaryRoom.roundToInt().coerceAtLeast(0)))
        val filterButtons = filterGroup.measure(loose)
        val finger = BAR_BUTTON.roundToPx()
        val target = summaryTarget.measure(
            Constraints.fixed((count.width * summaryScale).roundToInt().coerceAtLeast(finger), finger),
        )

        layout(width, (row + room + offset).roundToInt()) {
            val gone = part(progress, lerp(0.25f, 0f, collapsed), lerp(0.55f, 0.35f, collapsed))
            if (gone < 1f) {
                val place = titlePlace(
                    collapsed = collapsed,
                    titleHeight = title.height.toFloat(),
                    summaryHeight = summaryHeight.toFloat(),
                    smallTitle = smallTitle,
                    largeSummary = largeScale,
                    smallSummary = rowScale,
                )
                val lift = -20.dp.toPx() * gone
                title.placeWithLayer(side, 0) {
                    transformOrigin = TransformOrigin(0f, 0f)
                    scaleX = place.titleScale
                    scaleY = place.titleScale
                    translationY = place.titleTop + lift
                    alpha = (1f - gone) * titleAlpha
                }
                count.placeWithLayer(side, 0) {
                    transformOrigin = TransformOrigin(0f, 0f)
                    scaleX = place.summaryScale
                    scaleY = place.summaryScale
                    translationY = place.summaryTop + lift
                    alpha = (1f - gone) * titleAlpha
                }
                if (gone == 0f) {
                    val middle = place.summaryTop + summaryHeight * place.summaryScale / 2
                    val lowest = row + room + offset - finger
                    target.place(side, minOf(middle - finger / 2, lowest).roundToInt())
                }
            }
            // It slides below the bar when the list scrolls.
            if (progress > 0f && collapsed < 0.95f) {
                val top = row + (headerRoom(1f, titleRoom, 1f) - filterButtons.height) / 2 + offset
                filterButtons.placeWithLayer(side, top.roundToInt()) {
                    alpha = (1f - part(collapsed, 0.2f, 0.8f)) * filterRoom.coerceIn(0f, 1f)
                }
            }
            // The end of the bar pushes the settings aside, and the bar covers the badge.
            val covered = part(progress, 0f, 0.35f)
            if (covered < 1f) {
                val way = (SEARCH_ICON_FROM_END + SEARCH_CIRCLE / 2 - SEARCH_MARGIN).toPx()
                val push = way * progress.coerceAtLeast(0f)
                setup.placeWithLayer(width - BAR_END.roundToPx() - setup.width, (row - setup.height) / 2) {
                    translationX = push
                    alpha = 1f - covered
                }
                problem.placeWithLayer(problemLeft, (row - problem.height) / 2) { alpha = 1f - covered }
            }
            searchRow.place(0, 0)
        }
    }
}

private operator fun <T> List<T>.component6(): T = this[5]
private operator fun <T> List<T>.component7(): T = this[6]

/**
 * What the search asks of the screen around the list: to show the whole header whenever something else is asked
 * for, and to make room for the results when they are dragged. [ConversationList] itself begins at its top then.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SearchedList(
    state: ConversationsBarState,
    listState: LazyListState,
    scrollBehavior: TopAppBarScrollBehavior,
) {
    val keyboard = LocalSoftwareKeyboardController.current
    val motion = MaterialTheme.motionScheme
    LaunchedEffect(state.isSearching, state.query, state.filter) {
        if (state.isSearching && !state.isNarrowed && listState.canScrollBackward) {
            listState.animateToTop(scrollBehavior.state, motion.defaultSpatialSpec())
        } else {
            // The list goes there while it is laid out.
            withFrameNanos {}
            if (!listState.canScrollBackward) scrollBehavior.state.show(motion.defaultSpatialSpec())
        }
    }
    val isDragged by listState.interactionSource.collectIsDraggedAsState()
    LaunchedEffect(isDragged) { if (isDragged && state.isSearching) keyboard?.hide() }
}

/** With the whole [bar], which does not hear of a list that scrolls without a finger. */
@OptIn(ExperimentalMaterial3Api::class)
internal suspend fun LazyListState.animateToTop(bar: TopAppBarState, spec: AnimationSpec<Float>) = coroutineScope {
    launch { bar.moveTo(0f, spec) }
    animateScrollToItem(0)
    bar.contentOffset = 0f
}

@OptIn(ExperimentalMaterial3Api::class)
private suspend fun TopAppBarState.show(spec: AnimationSpec<Float>) {
    contentOffset = 0f
    moveTo(0f, spec)
}

@OptIn(ExperimentalMaterial3Api::class)
private suspend fun TopAppBarState.moveTo(
    offset: Float,
    spec: AnimationSpec<Float>,
) {
    if (heightOffset == offset) return
    animate(heightOffset, offset, animationSpec = spec) { value, _ -> heightOffset = value }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Filters(state: ConversationsBarState, offered: List<ConversationFilter>) {
    val motion = MaterialTheme.motionScheme
    val all = ConversationFilter.entries
    Row(
        modifier = if (state.isSearching) Modifier else Modifier.clearAndSetSemantics {},
        horizontalArrangement = Arrangement.spacedBy(ButtonGroupDefaults.ConnectedSpaceBetween),
    ) {
        all.forEachIndexed { index, filter ->
            AnimatedVisibility(
                visible = filter in offered,
                enter = fadeIn(motion.defaultEffectsSpec()) + expandHorizontally(motion.defaultSpatialSpec()),
                exit = fadeOut(motion.fastEffectsSpec()) + shrinkHorizontally(motion.defaultSpatialSpec()),
            ) {
                ToggleButton(
                    checked = state.chosen == filter,
                    // Not disabled while it closes, which would turn them grey before they are gone.
                    onCheckedChange = { if (state.isSearching) state.chosen = filter.takeIf { _ -> it } },
                    shapes = filterShapes(offered.indexOf(filter), offered.size),
                    contentPadding = PaddingValues(horizontal = 20.dp),
                    modifier = Modifier.graphicsLayer {
                        // The bar passes the last one first.
                        val start = 0.5f + 0.08f * (all.lastIndex - index)
                        val arrived = part(state.progress, start, start + 0.34f)
                        alpha = arrived
                        translationY = 16.dp.toPx() * (1f - arrived)
                    },
                ) {
                    Text(filter.label, maxLines = 1)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun filterShapes(index: Int, count: Int): ToggleButtonShapes {
    val alone = ButtonGroupDefaults.connectedButtonCheckedShape
    return when {
        count <= 1 -> ButtonGroupDefaults.connectedMiddleButtonShapes(shape = alone)
        index == 0 -> ButtonGroupDefaults.connectedLeadingButtonShapes()
        else -> ButtonGroupDefaults.connectedTrailingButtonShapes()
    }
}

private val SIDE = 16.dp
private val HEADER_BOTTOM = 16.dp
private val FADE = 12.dp

/** Follows the finger more evenly than the gesture of [CardStack]: here it is the whole way that it controls. */
private val BackGesture = CubicBezierEasing(0.25f, 0.5f, 0.5f, 1f)

/** A finger that pulls all the way leaves this much of the way to the spring. */
private const val PULL = 0.68f
private const val MAX_VELOCITY = 12f
