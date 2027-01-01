package io.github.m4r1vs.heycomputer.ui.main

import android.os.SystemClock
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.PriorityHigh
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.compose.ui.zIndex
import androidx.graphics.shapes.Morph
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.needsYou
import io.github.m4r1vs.heycomputer.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.onNeedsYouContainer
import io.github.m4r1vs.heycomputer.ui.theme.question
import java.time.ZoneId
import kotlin.math.hypot
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/**
 * What is going on, what nobody has seen, and what is done day by day, as one list. A conversation keeps its key for as long as it is shown,
 * whatever it is doing, so that it travels from group to group and is never swapped for another card.
 *
 * Every row takes its new size at once and only its looks follow, with the same spring that `animateItem` moves
 * the other rows with. That keeps the gaps between them constant on the way; a size that is animated in the
 * layout would make them chase a target that moves. It is the slow one, as the whole screen moves.
 *
 * With [words] it shows what a search has found: they are marked, and no question is open.
 */
@Composable
internal fun ConversationList(
    conversations: List<ListedConversation>,
    contentPadding: PaddingValues,
    /** On the screen, not below a card: nothing moves otherwise. */
    isVisible: Boolean,
    onOpen: (ListedConversation) -> Unit,
    onAnswer: (QuestionKey, isYes: Boolean) -> Unit,
    modifier: Modifier = Modifier,
    words: List<String> = emptyList(),
    /** Whatever the search asks for. The list begins at its top when that changes. */
    question: Any? = null,
    listState: LazyListState = rememberLazyListState(),
    /** Above the first row, for what went wrong. */
    banner: (@Composable () -> Unit)? = null,
) {
    val zone = ZoneId.systemDefault()
    val clock by wallClock(isRunning = isVisible)
    val today = dateOf(clock, zone)
    val groups = remember(conversations, today, zone) { groupConversations(conversations, today, zone) }
    // Only one asks at a time. The next one opens when this one is answered.
    val open = if (words.isEmpty()) conversations.firstOrNull { it.phase == ConversationPhase.ASKS } else null
    val now by elapsedClock(isRunning = isVisible && conversations.any { it.phase != ConversationPhase.DONE })
    KeepPlace(conversations, banner != null, question, listState)

    val motion = MaterialTheme.motionScheme
    LazyColumn(
        state = listState,
        contentPadding = contentPadding,
        verticalArrangement = Arrangement.spacedBy(GAP),
        modifier = modifier.fillMaxSize(),
    ) {
        if (banner != null) {
            item(key = "banner") {
                Box(Modifier.animateItem(placementSpec = motion.slowSpatialSpec()).padding(bottom = 10.dp)) { banner() }
            }
        }
        fun rows(of: List<ListedConversation>, group: List<ListedConversation>) = items(
            items = of,
            key = { it.id },
            contentType = { "conversation" },
        ) { conversation ->
            val isOpen = conversation === open
            ConversationRow(
                conversation = conversation,
                words = words,
                isOpen = isOpen,
                isFirst = isOpen || conversation === group.first(),
                isLast = isOpen || conversation === group.last(),
                isVisible = isVisible,
                time = {
                    conversation.startedAtMs?.let { SharedCopy.shared.time.elapsed(((now - it) / 1_000L).coerceAtLeast(0L)) }
                        ?: conversation.timeText(clock, zone)
                },
                onOpen = { onOpen(conversation) },
                onAnswer = onAnswer,
                modifier = Modifier
                    .animateItem(
                        fadeInSpec = motion.defaultEffectsSpec(),
                        placementSpec = motion.slowSpatialSpec(),
                        fadeOutSpec = motion.defaultEffectsSpec(),
                    )
                    // The one that asks rises over the others. The one that is done leaves beneath them.
                    .zIndex(if (isOpen) 1f else if (conversation.phase == ConversationPhase.DONE) -1f else 0f)
                    .padding(bottom = if (isOpen && group.isNotEmpty()) GAP_BELOW_OPEN else 0.dp),
            )
        }
        groups.forEachIndexed { index, (name, listed) ->
            if (name != null) {
                // Another one for a search: it fades there, where it would otherwise cross half of the rows on its way.
                item(key = if (words.isEmpty()) "group $name" else "found $name", contentType = "heading") {
                    Text(
                        text = name,
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier
                            .animateItem(placementSpec = motion.slowSpatialSpec())
                            // Below everything: what is done passes over it on its way down.
                            .zIndex(-2f)
                            .padding(start = EDGE, top = if (index == 0) 0.dp else 18.dp, bottom = 6.dp)
                            .semantics { heading() },
                    )
                }
            }
            rows(listed, listed.filter { it !== open })
        }
    }
}

/**
 * A list holds on to the row at its top. That is right while one reads the history and something changes above
 * it, but the row itself may be on its way to another group, and at the very top a new row or the banner would
 * stay hidden. Those who ask for something else want to see the first of what was found.
 */
@Composable
private fun KeepPlace(
    conversations: List<ListedConversation>,
    hasBanner: Boolean,
    question: Any?,
    listState: LazyListState,
) {
    val shown = Triple(conversations, hasBanner, question)
    val last = remember { arrayOf(shown) }
    SideEffect {
        val (before, hadBanner, lastQuestion) = last[0]
        last[0] = shown
        if (question != lastQuestion) {
            listState.requestScrollToItem(0)
            return@SideEffect
        }
        // The request would end a fling.
        if (before == conversations && hadBanner == hasBanner || listState.isScrollInProgress) return@SideEffect
        val index = listState.firstVisibleItemIndex
        val offset = listState.firstVisibleItemScrollOffset
        val top = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }?.key
        fun List<ListedConversation>.phaseOfTop() = firstOrNull { it.id == top }?.phase
        if (index == 0 && offset == 0 || before.phaseOfTop() != conversations.phaseOfTop()) {
            listState.requestScrollToItem(index, offset)
        }
    }
}

/** Ticks with the seconds of the times that are shown. */
@Composable
private fun elapsedClock(isRunning: Boolean): State<Long> =
    produceState(SystemClock.elapsedRealtime(), isRunning) {
        while (isRunning) {
            value = SystemClock.elapsedRealtime()
            delay(TICK_MS)
        }
    }

/** For the times that are only said to the minute, and for the day to end. */
@Composable
private fun wallClock(isRunning: Boolean): State<Long> =
    produceState(System.currentTimeMillis(), isRunning) {
        while (isRunning) {
            value = System.currentTimeMillis()
            delay(WALL_TICK_MS)
        }
    }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ConversationRow(
    conversation: ListedConversation,
    words: List<String>,
    isOpen: Boolean,
    isFirst: Boolean,
    isLast: Boolean,
    isVisible: Boolean,
    time: () -> String?,
    onOpen: () -> Unit,
    onAnswer: (QuestionKey, Boolean) -> Unit,
    modifier: Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val isDone = conversation.phase == ConversationPhase.DONE
    val interactions = remember { MutableInteractionSource() }
    val isPressed by interactions.isFeltPress()

    val topCorner by animateDpAsState(
        corner(isOpen, isPressed, isAtEnd = isFirst),
        motion.fastSpatialSpec(),
        label = "topCorner",
    )
    val bottomCorner by animateDpAsState(
        corner(isOpen, isPressed, isAtEnd = isLast),
        motion.fastSpatialSpec(),
        label = "bottomCorner",
    )
    val calm by animateColorAsState(
        if (isDone) colors.surfaceContainer else colors.surfaceContainerHigh,
        motion.defaultEffectsSpec(),
        label = "calm",
    )
    // The color grows out of the shape, and goes back into it.
    val bloom by animateFloatAsState(if (isOpen) 1f else 0f, motion.slowSpatialSpec(), label = "bloom")
    val bloomShape = remember { Morph(MaterialShapes.Cookie9Sided, MaterialShapes.Cookie9Sided).toPath(0f) }
    val bloomColor = colors.needsYouContainer
    val content by animateColorAsState(
        if (isOpen) colors.onNeedsYouContainer else colors.onSurface,
        motion.defaultEffectsSpec(),
        label = "content",
    )

    val scope = rememberCoroutineScope()
    val height = remember { Animatable(NO_HEIGHT) }
    val outline = remember { Path() }

    val textStart = if (isDone) EDGE else EDGE + MARK + 12.dp
    val textTop = if (isDone) DONE_TOP else 14.dp
    val shownStart by animateDpAsState(textStart, motion.slowSpatialSpec(), label = "textStart")
    val shownTop by animateDpAsState(textTop, motion.slowSpatialSpec(), label = "textTop")

    Box(
        modifier
            .fillMaxWidth()
            .onSizeChanged {
                val target = it.height.toFloat()
                scope.launch {
                    if (height.value == NO_HEIGHT) {
                        height.snapTo(target)
                    } else {
                        height.animateTo(target, motion.slowSpatialSpec())
                    }
                }
            }
            .drawWithContent {
                val shownHeight = if (height.value == NO_HEIGHT) size.height else height.value.coerceAtLeast(0f)
                val top = CornerRadius(topCorner.toPx().coerceIn(0f, shownHeight / 2))
                val bottom = CornerRadius(bottomCorner.toPx().coerceIn(0f, shownHeight / 2))
                outline.rewind()
                outline.addRoundRect(RoundRect(0f, 0f, size.width, shownHeight, top, top, bottom, bottom))
                clipPath(outline) {
                    drawRect(calm, size = size.copy(height = shownHeight))
                    if (bloom > 0.001f) drawBloom(bloomShape, bloomColor, bloom, shownHeight)
                    this@drawWithContent.drawContent()
                }
            }
            .clickable(interactions, ripple(), onClickLabel = SharedCopy.shared.list.open, onClick = onOpen)
            .semantics { conversation.spokenState()?.let { stateDescription = it } },
    ) {
        ConversationMark(
            phase = conversation.phase,
            isOpen = isOpen,
            step = conversation.line,
            seed = conversation.id.toInt() and Int.MAX_VALUE,
            isVisible = isVisible,
            modifier = Modifier.offset(EDGE, MARK_TOP).size(MARK),
        )
        // What is at the other edge stays there.
        val glide = Modifier.offset { IntOffset((shownStart - textStart).roundToPx(), 0) }
        Column {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(start = textStart, end = EDGE, top = textTop, bottom = textTop)
                    .offset { IntOffset(0, (shownTop - textTop).roundToPx()) },
                verticalArrangement = Arrangement.spacedBy(if (isDone) 4.dp else 0.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        text = markedText(conversation.title, words),
                        style = if (conversation.phase == ConversationPhase.ASKS || conversation.isUnseen) {
                            MaterialTheme.typography.titleMediumEmphasized
                        } else {
                            MaterialTheme.typography.titleMedium
                        },
                        color = content,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).alignByBaseline().then(glide),
                    )
                    RowTime(time, isOpen, Modifier.alignByBaseline())
                }
                // Not by their baselines: that of a line that slides moves with it.
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StatusLine(conversation, words, isOpen, Modifier.weight(1f).then(glide))
                    QueuedTurns(conversation)
                    if (conversation.isUnseen) UnseenDot()
                }
            }
            ConversationQuestion(
                question = conversation.question.takeIf { isOpen },
                onAnswer = onAnswer,
                onOpen = onOpen,
                modifier = Modifier.fillMaxWidth().padding(start = EDGE, end = EDGE, top = 2.dp, bottom = EDGE),
            )
        }
    }
}

/** What the shape and the color say. */
private fun ListedConversation.spokenState(): String? = when (phase) {
    ConversationPhase.ASKS -> SharedCopy.shared.turn.needsInput
    ConversationPhase.RUNS -> SharedCopy.shared.list.running
    // The line says so.
    ConversationPhase.WAITS -> null
    ConversationPhase.DONE -> if (isUnseen) SharedCopy.shared.list.unseen else null
}

/** The turns that are still to come after this one. */
@Composable
private fun QueuedTurns(conversation: ListedConversation) {
    if (conversation.waitingTurns == 0) return
    val spoken = SharedCopy.shared.list.moreQueued.replace("{n}", conversation.waitingTurns.toString())
    Text(
        text = "+${conversation.waitingTurns}",
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.semantics { contentDescription = spoken },
    )
}

/** How long it has been going on, or when it was. */
@Composable
private fun RowTime(time: () -> String?, isOpen: Boolean, modifier: Modifier) {
    Text(
        text = time() ?: return,
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.run { if (isOpen) onNeedsYouContainer else onSurfaceVariant },
        maxLines = 1,
        modifier = modifier,
    )
}

private fun corner(isOpen: Boolean, isPressed: Boolean, isAtEnd: Boolean): Dp = when {
    isPressed -> PRESSED_CORNER
    isOpen -> OPEN_CORNER
    isAtEnd -> OUTER_CORNER
    else -> INNER_CORNER
}

private fun DrawScope.drawBloom(shape: Path, color: Color, progress: Float, height: Float) {
    val center = Offset((EDGE + MARK / 2).toPx(), (MARK_TOP + MARK / 2).toPx())
    // Far enough for the dents of the shape to reach the opposite corner.
    val full = 2.3f * hypot(size.width - center.x, height)
    val diameter = lerp(MARK.toPx(), full, progress.coerceAtLeast(0f))
    translate(center.x - diameter / 2, center.y - diameter / 2) {
        scale(diameter, diameter, Offset.Zero) { drawPath(shape, color) }
    }
}

private enum class Tone { STEP, ASKS, ASKS_NEXT, QUIET, FAILED }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun StatusLine(conversation: ListedConversation, words: List<String>, isOpen: Boolean, modifier: Modifier) {
    val tone = when (conversation.phase) {
        ConversationPhase.ASKS -> if (isOpen) Tone.ASKS else Tone.ASKS_NEXT
        ConversationPhase.RUNS, ConversationPhase.WAITS -> Tone.STEP
        ConversationPhase.DONE -> if (conversation.isFailed && conversation.note == null) Tone.FAILED else Tone.QUIET
    }
    val line = conversation.note
        ?: if (isOpen) {
            SharedCopy.shared.turn.needsInput
        } else {
            remember(conversation, words) {
                excerpt(words, conversation.title, conversation.line, conversation.hidden)
            }
        }
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    Rolling(tone to line, modifier) { (shownTone, shownLine) ->
        val color = when (shownTone) {
            Tone.STEP, Tone.QUIET -> colors.onSurfaceVariant
            Tone.ASKS -> colors.onNeedsYouContainer
            Tone.ASKS_NEXT -> colors.needsYou
            Tone.FAILED -> colors.error
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            if (shownTone == Tone.FAILED) FailedMark()
            Text(
                text = markedText(shownLine, words),
                style = when (shownTone) {
                    Tone.ASKS, Tone.ASKS_NEXT -> type.bodyMediumEmphasized
                    Tone.STEP, Tone.QUIET, Tone.FAILED -> type.bodyMedium
                },
                color = color,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/** What nobody has opened yet, on any device. */
@Composable
internal fun UnseenDot(modifier: Modifier = Modifier) {
    Box(modifier.size(10.dp).background(MaterialTheme.colorScheme.primary, CircleShape))
}

/** Beside [SharedCopy.Turn.failed], wherever a list has one that failed. */
@Composable
internal fun FailedMark(modifier: Modifier = Modifier, tint: Color = MaterialTheme.colorScheme.error) {
    Icon(Icons.Rounded.PriorityHigh, contentDescription = null, modifier.size(16.dp), tint)
}

@Composable
private fun markedText(text: String, words: List<String>) = SpanStyle(
    color = MaterialTheme.colorScheme.primary,
    fontWeight = FontWeight.Bold,
).let { style -> remember(text, words, style) { marked(text, words, style) } }

/** The next one pushes the last one out at the top. */
@Composable
internal fun <T> Rolling(value: T, modifier: Modifier = Modifier, content: @Composable (T) -> Unit) {
    val motion = MaterialTheme.motionScheme
    AnimatedContent(
        targetState = value,
        modifier = modifier.clipToBounds(),
        transitionSpec = {
            (slideInVertically(motion.defaultSpatialSpec()) { it } + fadeIn(motion.defaultEffectsSpec()))
                .togetherWith(
                    slideOutVertically(motion.defaultSpatialSpec()) { -it } + fadeOut(motion.fastEffectsSpec()),
                )
                .using(null)
        },
        label = "rolling",
    ) { content(it) }
}

/** A tap is shorter than the corners need to answer it, so that it is held for a moment. */
@Composable
private fun InteractionSource.isFeltPress(): State<Boolean> = produceState(false, this) {
    interactions.collectLatest {
        when (it) {
            is PressInteraction.Press -> value = true
            is PressInteraction.Release, is PressInteraction.Cancel -> {
                delay(PRESS_MS)
                value = false
            }
        }
    }
}

private val EDGE = 16.dp
private val MARK = 40.dp
private val DONE_TOP = 16.dp
private val MARK_TOP = 16.dp
private val GAP = 2.dp
private val GAP_BELOW_OPEN = 6.dp
private val OPEN_CORNER = 32.dp
private val OUTER_CORNER = 20.dp
private val INNER_CORNER = 4.dp
private val PRESSED_CORNER = 20.dp

private const val NO_HEIGHT = -1f
private const val PRESS_MS = 120L

/** More often than the seconds change, so that none is skipped. */
private const val TICK_MS = 500L
private const val WALL_TICK_MS = 15_000L
