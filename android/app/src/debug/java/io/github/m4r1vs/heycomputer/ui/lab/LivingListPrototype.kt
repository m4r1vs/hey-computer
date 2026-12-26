package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.QuestionMark
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.ripple
import androidx.compose.material3.toPath
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.compose.ui.zIndex
import androidx.graphics.shapes.Morph
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlin.math.ceil
import kotlin.math.hypot
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/**
 * The first screen as one living list. A conversation keeps its key for as long as it is on the screen, whatever
 * its state, so that it travels from group to group and is never swapped for another card.
 *
 * Every row takes its new size at once and only its looks follow, with the same spring that `animateItem` moves
 * the other rows with. That keeps the gaps between them constant on the way; a size that is animated in the
 * layout would make them chase a target that moves. It is the slow one, as the whole screen moves.
 *
 * [state]: "" with a question, "running" where one is asked after a moment, "two" with two questions, "quiet".
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LivingListPrototype(state: String) {
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val list = remember { LivingList(state, scope, listState) }
    LaunchedEffect(list) { list.live(state) }

    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    var dockHeight by remember { mutableStateOf(0.dp) }
    val haptics = LocalHapticFeedback.current

    Box(Modifier.fillMaxSize()) {
        Scaffold(
            modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
            topBar = {
                LargeFlexibleTopAppBar(
                    // The bar has a style for each of its two sizes. Only the font is LabType.screen's.
                    title = {
                        Text(
                            SharedCopy.shared.sections.conversations,
                            fontFamily = Reforma1969FontFamily,
                            fontWeight = FontWeight.Bold,
                        )
                    },
                    subtitle = { Summary(list.conversations) },
                    actions = {
                        IconButton(onClick = {}) { Icon(Icons.Rounded.Search, "Search conversations") }
                        IconButton(onClick = {}) { Icon(Icons.Rounded.Settings, "Setup") }
                    },
                    scrollBehavior = scrollBehavior,
                )
            },
        ) { bar ->
            Conversations(
                list = list,
                listState = listState,
                padding = PaddingValues(
                    start = 16.dp,
                    end = 16.dp,
                    // Room for the first row to overshoot without going under the bar.
                    top = bar.calculateTopPadding() + 4.dp,
                    bottom = dockHeight + 8.dp,
                ),
                onAnswer = { id, answer ->
                    haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                    list.answer(id, answer)
                },
            )
        }
        Dock(
            onSend = list::ask,
            onHeight = { dockHeight = it },
            modifier = Modifier.align(Alignment.BottomCenter),
        )
    }
}

// ---- What happens ----

/** In the order of the screen. */
private enum class Phase { ASKS, RUNS, WAITS, DONE }

private data class Conversation(
    val id: Long,
    val title: String,
    val phase: Phase,
    /** The latest step while it runs, and the answer when it is done. */
    val line: String,
    val question: String = "",
    val elapsedSecs: Long = 0L,
    val age: String = "",
    val isFailed: Boolean = false,
    val isUnread: Boolean = false,
)

/** Stands in for the server: the script that the conversations follow. */
private class LivingList(state: String, private val scope: CoroutineScope, private val listState: LazyListState) {
    var conversations by mutableStateOf(start(state))
        private set

    /** Since the screen opened. */
    var seconds by mutableLongStateOf(0L)
        private set

    init {
        scope.launch {
            while (true) {
                delay(1_000L)
                seconds++
            }
        }
    }

    suspend fun live(state: String) {
        if (state == "running") {
            delay(ASKS_AFTER_MS)
            askAboutQuotes()
            return
        }
        // Steps arrive for the other one while the question waits.
        var step = 0
        while (this[QUOTES]?.phase == Phase.RUNS && this[RIDE]?.phase == Phase.ASKS) {
            delay(STEP_MS)
            if (this[RIDE]?.phase == Phase.ASKS) step(QUOTES, READING[++step % READING.size])
        }
    }

    fun answer(id: Long, isYes: Boolean) {
        if (this[id]?.phase != Phase.ASKS) return
        scope.launch {
            if (id == RIDE) {
                run(id, if (isYes) "Moving the meeting to 10:30" else "Keeping the meeting at 10:00")
                delay(STEP_MS)
                step(id, "Checking the way along the river")
                delay(STEP_MS)
                val meeting = if (isYes) "The meeting is at 10:30 now." else "The meeting stays at 10:00."
                finish(id, "Leave by 08:55. $meeting")
                delay(BEAT_MS)
                if (this@LivingList[PHOTOS]?.phase == Phase.WAITS) run(PHOTOS, "Looking for new photos")
                delay(STEP_MS)
                if (this@LivingList[QUOTES]?.phase == Phase.RUNS) askAboutQuotes()
            } else {
                run(id, if (isYes) "Writing to the second fitter" else "Adding up the three quotes")
                delay(STEP_MS)
                step(PHOTOS, "Copying 214 photos")
                delay(STEP_MS)
                finish(id, "Quote 2 leaves out taking the old kitchen away.")
                delay(STEP_MS)
                finish(PHOTOS, "214 new photos are backed up.")
            }
        }
    }

    fun ask(text: String) {
        val id = 1_000L + conversations.size
        val new = Conversation(id, text, Phase.RUNS, SharedCopy.shared.turn.thinking, elapsedSecs = -seconds)
        val at = conversations.count { it.phase == Phase.ASKS }
        conversations = conversations.toMutableList().apply { add(at, new) }
        keepPlace()
        scope.launch {
            delay(2 * STEP_MS)
            finish(id, "This is a prototype, so there is no answer.")
        }
    }

    fun open(id: Long) = change(id) { it.copy(isUnread = false) }

    private operator fun get(id: Long) = conversations.firstOrNull { it.id == id }

    private fun askAboutQuotes() = change(QUOTES) { it.copy(phase = Phase.ASKS, question = QUOTES_QUESTION) }

    private fun run(id: Long, step: String) = change(id) {
        // One that was queued starts to count now.
        val elapsed = if (it.phase == Phase.WAITS) -seconds else it.elapsedSecs
        it.copy(phase = Phase.RUNS, line = step, elapsedSecs = elapsed)
    }

    private fun step(id: Long, step: String) = change(id) { it.copy(line = step) }

    private fun finish(id: Long, answer: String) =
        change(id) { it.copy(phase = Phase.DONE, line = answer, age = "Now", isUnread = true) }

    /** It stays where it is as long as the order allows that, so that nothing moves without a reason. */
    private fun change(id: Long, to: (Conversation) -> Conversation) {
        val index = conversations.indexOfFirst { it.id == id }
        if (index < 0) return
        val changed = to(conversations[index])
        val next = conversations.toMutableList()
        next[index] = changed
        val isMoving = next.zipWithNext().any { (above, below) -> above.phase > below.phase }
        if (isMoving) {
            next.removeAt(index)
            next.add(next.indexOfFirst { it.phase >= changed.phase }.takeIf { it >= 0 } ?: next.size, changed)
        }
        conversations = next
        if (isMoving) keepPlace()
    }

    /** A list follows the row at its top, which may be on its way to the history. The request would end a fling. */
    private fun keepPlace() {
        if (listState.isScrollInProgress) return
        listState.requestScrollToItem(listState.firstVisibleItemIndex, listState.firstVisibleItemScrollOffset)
    }

    private companion object {
        const val RIDE = 201L
        const val QUOTES = 202L
        const val PHOTOS = 203L
        const val STEP_MS = 1_700L
        const val BEAT_MS = 700L
        const val ASKS_AFTER_MS = 5_000L
        val READING = listOf("Reading quote-2.pdf", "Reading quote-3.pdf", "Comparing the worktops")
        const val QUOTES_QUESTION = "Quote 2 leaves out taking the old kitchen away. Shall I ask them for the price?"

        fun start(state: String): List<Conversation> {
            val active = LabData.active.map { it.toConversation() }
            val history = LabData.history.map { it.toConversation() } + OLDER
            val ride = active.first { it.id == RIDE }
            return when (state) {
                "running" -> active.map {
                    if (it === ride) it.copy(phase = Phase.RUNS, line = "Checking the way along the river") else it
                } + history
                "two" -> active.map {
                    if (it.id == QUOTES) it.copy(phase = Phase.ASKS, question = QUOTES_QUESTION) else it
                } + history
                "quiet" -> history
                else -> active + history
            }
        }
    }
}

private fun HistoryActiveThread.toConversation() = Conversation(
    id = id,
    title = title,
    phase = when (status) {
        TurnStatus.NEEDS_ATTENTION -> Phase.ASKS
        TurnStatus.RUNNING -> Phase.RUNS
        else -> Phase.WAITS
    },
    line = latestStatus.orEmpty(),
    question = pendingQuestion?.question.orEmpty(),
    elapsedSecs = elapsedSecs,
)

private fun HistoryItem.toConversation() = Conversation(
    id = id,
    title = title,
    phase = Phase.DONE,
    line = errorPreview ?: answerPreview,
    age = relativeTime
        .replace(Regex(" minutes? ago"), " min")
        .replace(Regex(" hours? ago"), " h")
        .replace(Regex(" days? ago"), " d")
        .replaceFirstChar(Char::uppercase),
    isFailed = errorPreview != null,
)

/** A list this short would never scroll. */
private val OLDER = listOf(
    Triple("Which bin goes out this week?", "The paper one, on Thursday before 7.", "4 d"),
    Triple("Book the usual court for Saturday", "Court 3 is booked from 10:00 to 11:30.", "5 d"),
    Triple("Why is the bathroom fan so loud?", "Most likely dust on the blades. Cleaning takes five minutes.", "6 d"),
    Triple("Find the warranty of the dishwasher", "It is in Documents/Kitchen and ends in March.", "1 w"),
    Triple("Rename the scans by date", "38 files are renamed.", "1 w"),
    Triple("What was the name of that Lisbon café?", "You wrote down Café Janis in May.", "2 w"),
).mapIndexed { index, (title, answer, age) ->
    Conversation(id = 400L + index, title = title, phase = Phase.DONE, line = answer, age = age)
}

// ---- The bar and the dock ----

/** What is going on, as "1 needs your input · 2 running". Each part comes, counts and goes on its own. */
@Composable
private fun Summary(conversations: List<Conversation>) {
    val counts = Phase.entries.associateWith { phase -> conversations.count { it.phase == phase } }
    val parts = PARTS.map { it to counts.getValue(it) }
    val spoken = parts.filter { it.second > 0 }
        .joinToString { (phase, count) -> "$count ${phase.label(count)}" }
        .ifEmpty { NOTHING_RUNS }
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val enter = fadeIn(motion.defaultEffectsSpec()) + expandHorizontally(motion.defaultSpatialSpec(), Alignment.Start)
    val exit = fadeOut(motion.fastEffectsSpec()) + shrinkHorizontally(motion.defaultSpatialSpec(), Alignment.Start)

    Row(
        Modifier.clearAndSetSemantics {
            contentDescription = spoken
            liveRegion = LiveRegionMode.Polite
        },
    ) {
        AnimatedVisibility(parts.all { it.second == 0 }, enter = enter, exit = exit) {
            Text(NOTHING_RUNS, maxLines = 1, softWrap = false)
        }
        parts.forEachIndexed { index, (phase, count) ->
            AnimatedVisibility(count > 0, enter = enter, exit = exit) {
                Row {
                    AnimatedVisibility(parts.take(index).any { it.second > 0 }, enter = enter, exit = exit) {
                        Text("  ·  ", maxLines = 1, softWrap = false)
                    }
                    // While it goes away it still says how many there were.
                    var shown by remember { mutableStateOf(count) }
                    if (count > 0) shown = count
                    val isUrgent = phase == Phase.ASKS
                    val color = if (isUrgent) colors.tertiary else Color.Unspecified
                    val weight = if (isUrgent) FontWeight.Bold else null
                    Rolling(shown) { Text("$it", color = color, fontWeight = weight) }
                    Text(" ${phase.label(shown)}", color = color, fontWeight = weight, maxLines = 1, softWrap = false)
                }
            }
        }
    }
}

private fun Phase.label(count: Int): String = when (this) {
    Phase.ASKS -> if (count == 1) "needs your input" else "need your input"
    Phase.RUNS -> "running"
    Phase.WAITS -> "queued"
    Phase.DONE -> "done"
}

private val PARTS = listOf(Phase.ASKS, Phase.RUNS, Phase.WAITS)

/** The next one pushes the last one out at the top. */
@Composable
private fun <T> Rolling(value: T, modifier: Modifier = Modifier, content: @Composable (T) -> Unit) {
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

/** As the app has it, on made-up content. */
@Composable
private fun Dock(onSend: (String) -> Unit, onHeight: (Dp) -> Unit, modifier: Modifier) {
    var text by remember { mutableStateOf("") }
    val density = LocalDensity.current
    val background = MaterialTheme.colorScheme.background
    Box(
        modifier
            .onSizeChanged { onHeight(with(density) { it.height.toDp() }) }
            .drawBehind {
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, background), endY = 44.dp.toPx()))
            }
            .windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars))
            .padding(horizontal = 12.dp, vertical = 8.dp),
    ) {
        Composer(
            text = text,
            onTextChange = { text = it },
            placeholder = SharedCopy.shared.ask.placeholder,
            onSend = {
                onSend(text.trim())
                text = ""
            },
            onDictate = {},
        )
    }
}

// ---- The list ----

@Composable
private fun Conversations(
    list: LivingList,
    listState: LazyListState,
    padding: PaddingValues,
    onAnswer: (Long, Boolean) -> Unit,
) {
    val all = list.conversations
    val (history, active) = all.partition { it.phase == Phase.DONE }
    // Only one asks at a time. The next one opens when this one is answered.
    val open = active.firstOrNull { it.phase == Phase.ASKS }
    val group = active - setOfNotNull(open)

    val motion = MaterialTheme.motionScheme
    LazyColumn(
        state = listState,
        contentPadding = padding,
        verticalArrangement = Arrangement.spacedBy(GAP),
        modifier = Modifier.fillMaxSize(),
    ) {
        fun rows(of: List<Conversation>) = items(of, key = { it.id }) { conversation ->
            val isOpen = conversation === open
            val group = if (conversation.phase == Phase.DONE) history else group
            ConversationRow(
                conversation = conversation,
                isOpen = isOpen,
                isFirst = isOpen || conversation === group.first(),
                isLast = isOpen || conversation === group.last(),
                seconds = { list.seconds },
                onOpen = { list.open(conversation.id) },
                onAnswer = { onAnswer(conversation.id, it) },
                modifier = Modifier
                    .animateItem(
                        fadeInSpec = motion.defaultEffectsSpec(),
                        placementSpec = motion.slowSpatialSpec(),
                        fadeOutSpec = motion.defaultEffectsSpec(),
                    )
                    // The one that asks rises over the others. The one that is done leaves beneath them.
                    .zIndex(if (isOpen) 1f else if (conversation.phase == Phase.DONE) -1f else 0f)
                    .padding(bottom = if (isOpen && group.isNotEmpty()) GAP_BELOW_OPEN else 0.dp),
            )
        }
        rows(active)
        item(key = "history") {
            Text(
                text = "History",
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier
                    .animateItem(placementSpec = motion.slowSpatialSpec())
                    // Below everything: what is done passes over it on its way down.
                    .zIndex(-2f)
                    .padding(start = 16.dp, top = if (active.isEmpty()) 0.dp else 18.dp, bottom = 6.dp)
                    .semantics { heading() },
            )
        }
        rows(history)
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ConversationRow(
    conversation: Conversation,
    isOpen: Boolean,
    isFirst: Boolean,
    isLast: Boolean,
    seconds: () -> Long,
    onOpen: () -> Unit,
    onAnswer: (Boolean) -> Unit,
    modifier: Modifier,
) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    val isDone = conversation.phase == Phase.DONE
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
    val bloomShape = remember { Morph(ASKING, ASKING).toPath(0f) }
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
    val textTop = if (isDone) 9.dp else 14.dp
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
            .clickable(interactions, indication = ripple(), onClick = onOpen),
    ) {
        StatusShape(
            phase = conversation.phase,
            isOpen = isOpen,
            step = conversation.line,
            seed = conversation.id.toInt(),
            modifier = Modifier.offset(EDGE, MARK_TOP).size(MARK),
        )
        // The time is at the other edge and stays there.
        val glide = Modifier.offset { IntOffset((shownStart - textStart).roundToPx(), 0) }
        Column {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(start = textStart, end = EDGE, top = textTop, bottom = textTop)
                    .offset { IntOffset(0, (shownTop - textTop).roundToPx()) },
            ) {
                Text(
                    text = conversation.title,
                    style = when {
                        !isDone || conversation.isUnread -> MaterialTheme.typography.titleMediumEmphasized
                        else -> MaterialTheme.typography.bodyLarge
                    },
                    color = content,
                    maxLines = if (isDone) 1 else 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = glide,
                )
                // Not by their baselines: that of a line that slides moves with it.
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StatusLine(conversation, isOpen, Modifier.weight(1f).then(glide))
                    Time(conversation, seconds, Modifier)
                }
            }
            Lingering(isOpen, Modifier.fillMaxWidth()) {
                Question(
                    question = conversation.question,
                    onAnswer = onAnswer,
                    modifier = Modifier.padding(start = EDGE, end = EDGE, top = 2.dp, bottom = EDGE),
                )
            }
        }
    }
}

/** How long it has been running, or how long ago it was. One that waits has neither. */
@Composable
private fun Time(conversation: Conversation, seconds: () -> Long, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    Crossfade(conversation.phase, modifier, MaterialTheme.motionScheme.defaultEffectsSpec(), label = "time") { phase ->
        Text(
            text = when (phase) {
                Phase.RUNS -> formatElapsed(conversation.elapsedSecs + seconds())
                Phase.DONE -> conversation.age
                Phase.ASKS, Phase.WAITS -> ""
            },
            style = MaterialTheme.typography.labelMedium.copy(fontFeatureSettings = "tnum"),
            color = if (phase == Phase.DONE && conversation.isUnread) colors.primary else colors.onSurfaceVariant,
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
private fun StatusLine(conversation: Conversation, isOpen: Boolean, modifier: Modifier) {
    val words = SharedCopy.shared.turn
    val (tone, line) = when (conversation.phase) {
        Phase.ASKS -> if (isOpen) Tone.ASKS to words.needsInput else Tone.ASKS_NEXT to conversation.question
        Phase.RUNS -> Tone.STEP to conversation.line
        Phase.WAITS -> Tone.STEP to words.queued.trimEnd('…')
        Phase.DONE -> (if (conversation.isFailed) Tone.FAILED else Tone.QUIET) to conversation.line
    }
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    Rolling(tone to line, modifier) { (shownTone, shownLine) ->
        Text(
            text = shownLine,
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

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Question(question: String, onAnswer: (Boolean) -> Unit, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    // The next question opens where the last one was: a double tap on Yes must not answer both.
    var isReady by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(ANSWERABLE_AFTER_MS)
        isReady = true
    }
    Column(modifier) {
        Text(question, style = LabType.headline, color = colors.onTertiaryContainer)
        Row(
            Modifier.fillMaxWidth().padding(top = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val answer = Modifier.weight(1f).height(48.dp)
            Button(
                onClick = { if (isReady) onAnswer(true) },
                shapes = ButtonDefaults.shapes(),
                colors = ButtonDefaults.buttonColors(colors.onTertiaryContainer, colors.tertiaryContainer),
                modifier = answer,
            ) { Text(SharedCopy.shared.turn.yes, style = MaterialTheme.typography.titleMediumEmphasized) }
            Button(
                onClick = { if (isReady) onAnswer(false) },
                shapes = ButtonDefaults.shapes(),
                colors = ButtonDefaults.buttonColors(
                    colors.onTertiaryContainer.copy(alpha = 0.12f),
                    colors.onTertiaryContainer,
                ),
                modifier = answer,
            ) { Text(SharedCopy.shared.turn.no, style = MaterialTheme.typography.titleMediumEmphasized) }
        }
    }
}

/** Takes no room any more as soon as it is not [visible], but is still there until it has faded. */
@Composable
private fun Lingering(visible: Boolean, modifier: Modifier, content: @Composable () -> Unit) {
    val motion = MaterialTheme.motionScheme
    val shown by animateFloatAsState(
        if (visible) 1f else 0f,
        if (visible) motion.slowEffectsSpec() else motion.fastEffectsSpec(),
        label = "lingering",
    )
    if (!visible && shown <= 0f) return
    Box(
        modifier
            .layout { measurable, constraints ->
                val placeable = measurable.measure(constraints)
                layout(placeable.width, if (visible) placeable.height else 0) { placeable.place(0, 0) }
            }
            .alpha(shown.coerceIn(0f, 1f)),
    ) { content() }
}

// ---- The shape ----

/**
 * The state of a conversation as one of Material's shapes. It turns and changes while the conversation runs, at
 * once when there is a new [step]; it is large and still with a question; and a small circle while it waits.
 * The [seed] keeps those of two rows from being the same.
 */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun StatusShape(phase: Phase, isOpen: Boolean, step: String, seed: Int, modifier: Modifier) {
    val motion = MaterialTheme.motionScheme
    val colors = MaterialTheme.colorScheme
    val now by rememberUpdatedState(phase to step)
    val initial = remember { shapeFor(phase, seed) }
    var morph by remember { mutableStateOf(Morph(initial, initial)) }
    val change = remember { Animatable(1f) }
    val angle = remember { Animatable(0f) }

    LaunchedEffect(Unit) {
        val canMove = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        var last = initial
        var beat = seed
        while (true) {
            val seen = now
            val next = shapeFor(seen.first, beat)
            if (next !== last) {
                // From a whole shape to a whole shape: a change that comes in between waits for this one to settle.
                morph = Morph(last, next)
                change.snapTo(0f)
                change.animateTo(1f, motion.defaultSpatialSpec())
                last = next
            }
            if (seen.first == Phase.RUNS && canMove) {
                withTimeoutOrNull(SHAPE_MS) { snapshotFlow { now }.first { it != seen } }
                beat++
            } else {
                snapshotFlow { now }.first { it != seen }
            }
        }
    }
    LaunchedEffect(phase == Phase.RUNS) {
        val canMove = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f
        if (phase == Phase.RUNS && canMove) {
            // No spring turns forever at one speed.
            while (true) angle.animateTo(angle.value + 360f, tween(TURN_MS, easing = LinearEasing))
        } else {
            // On to where the shape with nine sides stands upright.
            angle.animateTo(ceil(angle.value / 40f) * 40f, motion.slowSpatialSpec())
        }
    }

    val size by animateDpAsState(
        when (phase) {
            Phase.ASKS -> 42.dp
            Phase.RUNS -> 32.dp
            Phase.WAITS -> 14.dp
            Phase.DONE -> 0.dp
        },
        motion.defaultSpatialSpec(),
        label = "markSize",
    )
    val color by animateColorAsState(
        when (phase) {
            // In a dark theme the tertiary color is nearly that of the open row.
            Phase.ASKS -> if (isOpen) colors.onTertiaryContainer else colors.tertiary
            Phase.WAITS -> colors.outlineVariant
            Phase.RUNS, Phase.DONE -> colors.primary
        },
        motion.defaultEffectsSpec(),
        label = "markColor",
    )
    val asks by animateFloatAsState(
        if (phase == Phase.ASKS) 1f else 0f,
        motion.defaultSpatialSpec(),
        label = "asks",
    )
    val path = remember { Path() }

    Box(modifier, Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val diameter = size.toPx()
            if (diameter <= 0f) return@Canvas
            morph.toPath(change.value, path)
            val middle = path.getBounds().center
            rotate(angle.value) {
                translate(center.x, center.y) {
                    scale(diameter, diameter, Offset.Zero) {
                        translate(-middle.x, -middle.y) { drawPath(path, color) }
                    }
                }
            }
        }
        if (asks > 0.01f) {
            Icon(
                Icons.Rounded.QuestionMark,
                contentDescription = null,
                tint = if (isOpen) colors.tertiaryContainer else colors.onTertiary,
                modifier = Modifier.size(22.dp).scale(asks).alpha(asks.coerceIn(0f, 1f)),
            )
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private fun shapeFor(phase: Phase, beat: Int) = when (phase) {
    Phase.ASKS -> ASKING
    Phase.RUNS -> RUNNING[beat % RUNNING.size]
    Phase.WAITS, Phase.DONE -> MaterialShapes.Circle
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val ASKING = MaterialShapes.Cookie9Sided

/** Those of the thinking wave that can still be told apart when they are this small. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private val RUNNING = listOf(
    MaterialShapes.Clover4Leaf,
    MaterialShapes.Sunny,
    MaterialShapes.Pentagon,
    MaterialShapes.SoftBurst,
    MaterialShapes.Cookie4Sided,
)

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

private fun formatElapsed(secs: Long): String =
    if (secs < 60L) "${secs}s" else "${secs / 60L}m ${(secs % 60L).toString().padStart(2, '0')}s"

private const val NOTHING_RUNS = "Nothing running"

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
private const val SHAPE_MS = 1_800L
private const val TURN_MS = 12_000
private const val PRESS_MS = 120L
private const val ANSWERABLE_AFTER_MS = 500L
