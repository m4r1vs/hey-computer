package io.github.m4r1vs.heycomputer.ui.main

import android.os.SystemClock
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.Crossfade
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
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
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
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
import kotlin.math.hypot
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/**
 * What is going on and what is done, as one list. A conversation keeps its key for as long as it is shown,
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
    val (history, active) = remember(conversations) {
        conversations.partition { it.phase == ConversationPhase.DONE }
    }
    // Only one asks at a time. The next one opens when this one is answered.
    val open = if (words.isEmpty()) active.firstOrNull { it.phase == ConversationPhase.ASKS } else null
    val group = active.filter { it !== open }
    val now by elapsedClock(isRunning = isVisible && active.isNotEmpty())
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
                now = { now },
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
        rows(active, group)
        if (history.isNotEmpty()) {
            // Another one for a search: it fades there, where it would otherwise cross half of the rows on its way.
            item(key = if (words.isEmpty()) "history" else "history-found") {
                Text(
                    text = "History",
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier
                        .animateItem(placementSpec = motion.slowSpatialSpec())
                        // Below everything: what is done passes over it on its way down.
                        .zIndex(-2f)
                        .padding(start = EDGE, top = if (active.isEmpty()) 0.dp else 18.dp, bottom = 6.dp)
                        .semantics { heading() },
                )
            }
        }
        rows(history, history)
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

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ConversationRow(
    conversation: ListedConversation,
    words: List<String>,
    isOpen: Boolean,
    isFirst: Boolean,
    isLast: Boolean,
    isVisible: Boolean,
    now: () -> Long,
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
        if (isDone) colors.surfaceContainerLow else colors.surfaceContainerHigh,
        motion.defaultEffectsSpec(),
        label = "calm",
    )
    // The color grows out of the shape, and goes back into it.
    val bloom by animateFloatAsState(if (isOpen) 1f else 0f, motion.slowSpatialSpec(), label = "bloom")
    val bloomShape = remember { Morph(MaterialShapes.Cookie9Sided, MaterialShapes.Cookie9Sided).toPath(0f) }
    val bloomColor = colors.tertiaryContainer
    val content by animateColorAsState(
        if (isOpen) colors.onTertiaryContainer else colors.onSurface,
        motion.defaultEffectsSpec(),
        label = "content",
    )

    val scope = rememberCoroutineScope()
    val height = remember { Animatable(NO_HEIGHT) }
    val outline = remember { Path() }

    val textStart = if (isDone) EDGE else EDGE + MARK + 12.dp
    val textTop = if (isDone) 10.dp else 14.dp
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
            .clickable(interactions, ripple(), onClickLabel = "Open conversation", onClick = onOpen)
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
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        text = markedText(conversation.title, words),
                        style = when (conversation.phase) {
                            ConversationPhase.ASKS -> MaterialTheme.typography.titleMediumEmphasized
                            ConversationPhase.RUNS, ConversationPhase.WAITS -> MaterialTheme.typography.titleMedium
                            ConversationPhase.DONE -> MaterialTheme.typography.bodyLarge
                        },
                        color = content,
                        maxLines = if (isDone) 1 else 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).then(glide),
                    )
                    TurnCount(conversation, Modifier.align(Alignment.CenterVertically))
                }
                // Not by their baselines: that of a line that slides moves with it.
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StatusLine(conversation, words, isOpen, Modifier.weight(1f).then(glide))
                    Time(conversation, isOpen, now)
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
    ConversationPhase.RUNS -> "Running"
    // The line says so.
    ConversationPhase.WAITS -> null
    ConversationPhase.DONE -> if (isFailed) "Failed" else null
}

/** The turns that there were, or those that are still to come. One is not worth a number. */
@Composable
private fun TurnCount(conversation: ListedConversation, modifier: Modifier) {
    val (text, spoken) = when {
        conversation.waitingTurns > 0 ->
            "+${conversation.waitingTurns}" to "${conversation.waitingTurns} more queued"

        conversation.turnCount > 1 -> "${conversation.turnCount}" to "${conversation.turnCount} turns"
        else -> return
    }
    Text(
        text = text,
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier.semantics { contentDescription = spoken },
    )
}

/** How long it has been going on, or how long ago it was. */
@Composable
private fun Time(conversation: ListedConversation, isOpen: Boolean, now: () -> Long) {
    val color = MaterialTheme.colorScheme.run { if (isOpen) onTertiaryContainer else onSurfaceVariant }
    Crossfade(
        targetState = conversation.phase == ConversationPhase.DONE,
        animationSpec = MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "time",
    ) { isDone ->
        Text(
            text = if (isDone) {
                conversation.age
            } else {
                conversation.startedAtMs?.let { formatElapsed((now() - it) / 1_000L) }.orEmpty()
            },
            style = MaterialTheme.typography.labelMedium,
            color = color,
            maxLines = 1,
        )
    }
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
        Text(
            text = markedText(shownLine, words),
            style = when (shownTone) {
                Tone.STEP -> type.bodyMedium
                Tone.ASKS, Tone.ASKS_NEXT -> type.bodyMediumEmphasized
                Tone.QUIET, Tone.FAILED -> type.bodySmall
            },
            color = when (shownTone) {
                Tone.STEP, Tone.QUIET -> colors.onSurfaceVariant
                Tone.ASKS -> colors.onTertiaryContainer
                Tone.ASKS_NEXT -> colors.tertiary
                Tone.FAILED -> colors.error
            },
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth(),
        )
    }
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
