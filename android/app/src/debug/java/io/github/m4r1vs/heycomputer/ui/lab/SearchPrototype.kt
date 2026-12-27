package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.zIndex
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.main.ConnectionProblemBadge
import io.github.m4r1vs.heycomputer.ui.main.ConversationFilter
import io.github.m4r1vs.heycomputer.ui.main.ConversationsBar
import io.github.m4r1vs.heycomputer.ui.main.filterActiveThreads
import io.github.m4r1vs.heycomputer.ui.main.filterHistoryItems
import io.github.m4r1vs.heycomputer.ui.main.label
import io.github.m4r1vs.heycomputer.ui.main.rememberConversationsBarState
import io.github.m4r1vs.heycomputer.ui.main.SearchedList
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlinx.coroutines.delay

/**
 * The production bar of the conversations over sample rows, with a server that needs a moment to answer.
 *
 * [state]: "" with a question and a running turn, "opened" as the overlay opens it, "quiet" with nothing active,
 * "one" with only a running turn, "offline" with the badge, "unpaired" without a search,
 * "later" as the overlay opens it in an app that is there already.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SearchPrototype(state: String) {
    var token by remember { mutableStateOf(if (state == "opened") 1 else 0) }
    LaunchedEffect(Unit) {
        if (state != "later") return@LaunchedEffect
        delay(LATER_MS)
        token++
    }
    val canSearch = state != "unpaired"
    val bar = rememberConversationsBarState(searchRequestToken = token, canSearch = canSearch)
    val listState = rememberLazyListState()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val all = when (state) {
        "quiet", "unpaired" -> emptyList()
        "one" -> LabData.active.filter { it.status != TurnStatus.NEEDS_ATTENTION }
        else -> LabData.active
    }

    val query = bar.query.trim()
    var fromServer by remember { mutableStateOf(emptyList<HistoryItem>()) }
    var answeredQuery by remember { mutableStateOf("") }
    val isLoading = query.isNotEmpty() && query != answeredQuery
    LaunchedEffect(query) {
        if (query.isEmpty()) {
            answeredQuery = ""
            fromServer = emptyList()
        } else {
            delay(SERVER_MS)
            fromServer = (fromServer + filterHistoryItems(SearchData.older, query)).distinctBy { it.id }
            answeredQuery = query
        }
    }
    val filter = bar.filter
    val active = filterActiveThreads(all, query).filter { filter?.finds(it.status) ?: true }
    val pool = if (query.isEmpty()) SearchData.recent else SearchData.recent + fromServer
    val history = if (filter == null) filterHistoryItems(pool, query) else emptyList()

    SearchedList(bar, listState, scrollBehavior, results = active to history)
    Box(Modifier.fillMaxSize()) {
        Scaffold(
            modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
            topBar = {
                ConversationsBar(
                    state = bar,
                    scrollBehavior = scrollBehavior,
                    isLoading = isLoading,
                    filters = ConversationFilter.offered(all.map { it.status }, bar.filter),
                    canSearch = canSearch,
                    isActive = true,
                    onOpenSetup = {},
                    connection = {
                        if (state == "offline") ConnectionProblemBadge(WsConnectionState.Revoked)
                    },
                    summary = { Summary(all) },
                )
            },
        ) { padding ->
            Results(
                listState = listState,
                active = active,
                history = history,
                words = remember(query) { query.split(' ').filter(String::isNotBlank) },
                isAnswered = !isLoading,
                bar = padding,
            )
        }
        Dock({ bar.progress }, bar.isSearching, Modifier.align(Alignment.BottomCenter))
    }
}

@Composable
private fun Summary(active: List<HistoryActiveThread>) {
    val asks = active.count { it.status == TurnStatus.NEEDS_ATTENTION }
    val parts = listOfNotNull(
        "$asks needs your input".takeIf { asks > 0 },
        active.count { it.status == TurnStatus.RUNNING }.takeIf { it > 0 }?.let { "$it running" },
        active.count { it.status == TurnStatus.QUEUED }.takeIf { it > 0 }?.let { "$it queued" },
    )
    Text(
        text = buildAnnotatedString {
            append(parts.joinToString("  ·  ").ifEmpty { "Nothing running" })
            if (asks > 0) {
                val urgent = SpanStyle(color = MaterialTheme.colorScheme.tertiary, fontWeight = FontWeight.Bold)
                addStyle(urgent, 0, parts.first().length)
            }
        },
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

/** The input bar of the app leaves downwards while the search opens, and the keyboard takes its place. */
@Composable
private fun Dock(progress: () -> Float, isSearching: Boolean, modifier: Modifier = Modifier) {
    val background = MaterialTheme.colorScheme.surface
    var draft by remember { mutableStateOf("") }
    var isFocused by remember { mutableStateOf(false) }
    Box(
        modifier
            .fillMaxWidth()
            .graphicsLayer { translationY = size.height * progress().coerceIn(0f, 1f) }
            .drawBehind {
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, background), endY = 40.dp.toPx()))
            }
            .then(if (isFocused) Modifier.imePadding() else Modifier)
            .navigationBarsPadding()
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .onFocusChanged { isFocused = it.hasFocus }
            .focusProperties { canFocus = !isSearching }
            .then(if (isSearching) Modifier.clearAndSetSemantics {} else Modifier),
    ) {
        Composer(
            text = draft,
            onTextChange = { draft = it },
            placeholder = SharedCopy.shared.ask.placeholder,
            onSend = { draft = "" },
            onDictate = {},
        )
    }
}

// ---- The list ----

@Composable
private fun Results(
    listState: LazyListState,
    active: List<HistoryActiveThread>,
    history: List<HistoryItem>,
    words: List<String>,
    isAnswered: Boolean,
    bar: PaddingValues,
) {
    val navigation = WindowInsets.navigationBars.asPaddingValues()
    val ime = WindowInsets.ime.asPaddingValues()
    LazyColumn(
        state = listState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = remember(bar, navigation, ime) { ListPadding(bar, navigation, ime) },
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        if (active.isNotEmpty()) {
            itemsIndexed(active, key = { _, it -> "active-${it.id}" }) { index, thread ->
                Segment(isFirst = index == 0, isLast = index == active.lastIndex, modifier = moving()) {
                    ActiveRow(thread, words)
                }
            }
        }
        if (history.isNotEmpty()) {
            // A search moves the heading so far that it would cross other rows. As another item it fades instead.
            item(key = "history-${words.isEmpty()}") {
                GroupTitle("History", history.size, moving().zIndex(-2f))
            }
            itemsIndexed(history, key = { _, it -> "history-${it.id}" }) { index, item ->
                Segment(isFirst = index == 0, isLast = index == history.lastIndex, modifier = moving()) {
                    HistoryRow(item, words)
                }
            }
        }
        if (active.isEmpty() && history.isEmpty() && isAnswered) {
            item(key = "nothing") {
                Text(
                    text = "No matching conversations",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = moving()
                        .fillMaxWidth()
                        .padding(vertical = 40.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
        }
    }
}

/** Read while the list is laid out, so that the moving keyboard does not recompose it in each frame. */
private class ListPadding(
    private val bar: PaddingValues,
    private val navigation: PaddingValues,
    private val ime: PaddingValues,
) : PaddingValues {
    override fun calculateLeftPadding(layoutDirection: LayoutDirection): Dp = 16.dp
    override fun calculateRightPadding(layoutDirection: LayoutDirection): Dp = 16.dp
    override fun calculateTopPadding(): Dp = bar.calculateTopPadding() + 4.dp
    override fun calculateBottomPadding(): Dp =
        maxOf(ime.calculateBottomPadding(), navigation.calculateBottomPadding() + DOCK_HEIGHT) + 16.dp
}

@Composable
private fun LazyItemScope.moving(): Modifier {
    val motion = MaterialTheme.motionScheme
    return Modifier.animateItem(
        // Slower than the way out: where one row takes the place of another, both texts would show at once.
        fadeInSpec = motion.slowEffectsSpec(),
        placementSpec = motion.defaultSpatialSpec(),
        // Out of the way before the rows below it arrive.
        fadeOutSpec = motion.fastEffectsSpec(),
    )
}

@Composable
private fun GroupTitle(title: String, count: Int, modifier: Modifier) {
    Row(
        modifier = modifier.fillMaxWidth().padding(top = 14.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.semantics { heading() },
        )
        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHighest) {
            Text(
                text = count.toString(),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
            )
        }
    }
}

/** One row of a group. The large corners go to whichever rows are first and last now. */
@Composable
private fun Segment(isFirst: Boolean, isLast: Boolean, modifier: Modifier, content: @Composable () -> Unit) {
    val interaction = remember { MutableInteractionSource() }
    val isPressed by interaction.collectIsPressedAsState()
    val spec = MaterialTheme.motionScheme.fastSpatialSpec<Dp>()
    val top by animateDpAsState(if (isFirst || isPressed) OUTER_CORNER else INNER_CORNER, spec, label = "top")
    val bottom by animateDpAsState(if (isLast || isPressed) OUTER_CORNER else INNER_CORNER, spec, label = "bottom")
    val above = top.coerceAtLeast(0.dp)
    val below = bottom.coerceAtLeast(0.dp)
    Surface(
        onClick = {},
        interactionSource = interaction,
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(above, above, below, below),
        color = MaterialTheme.colorScheme.surfaceContainer,
    ) {
        Column(
            modifier = Modifier.heightIn(min = 72.dp).padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
        ) {
            content()
        }
    }
}

@Composable
private fun ActiveRow(thread: HistoryActiveThread, words: List<String>) {
    val colors = MaterialTheme.colorScheme
    val (container, content) = when (thread.status) {
        TurnStatus.NEEDS_ATTENTION -> colors.tertiaryContainer to colors.onTertiaryContainer
        TurnStatus.RUNNING -> colors.primaryContainer to colors.onPrimaryContainer
        else -> colors.surfaceContainerHighest to colors.onSurfaceVariant
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) {
            Surface(shape = CircleShape, color = container) {
                Text(
                    text = thread.status.label,
                    style = MaterialTheme.typography.labelSmall,
                    color = content,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                )
            }
        }
        val seconds = thread.elapsedSecs
        Aside(if (seconds < 60) "${seconds}s" else "${seconds / 60}m ${(seconds % 60).toString().padStart(2, '0')}s")
    }
    RowTitle(thread.title, words)
    val detail = detail(
        words = words,
        title = thread.title,
        usual = thread.pendingQuestion?.question ?: thread.latestStatus.orEmpty(),
        others = listOf(thread.pendingQuestion?.question, thread.latestStatus, thread.request),
    )
    if (detail.isNotEmpty()) RowDetail(detail, words)
}

@Composable
private fun HistoryRow(item: HistoryItem, words: List<String>) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.weight(1f)) { RowTitle(item.title, words) }
        Aside(item.relativeTime, Modifier.padding(top = 4.dp))
    }
    RowDetail(
        text = detail(
            words = words,
            title = item.title,
            usual = item.answerPreview.ifBlank { item.errorPreview ?: item.requestPreview },
            others = listOf(item.requestPreview, item.answerPreview, item.errorPreview),
        ),
        words = words,
    )
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RowTitle(text: String, words: List<String>) {
    Text(
        text = marked(text, words),
        style = MaterialTheme.typography.titleMedium,
        color = MaterialTheme.colorScheme.onSurface,
        maxLines = 2,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun RowDetail(text: String, words: List<String>) {
    Text(
        text = marked(text, words),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
private fun Aside(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

/** [text] with each place where one of [words] was found in the emphasized weight and the accent color. */
@Composable
private fun marked(text: String, words: List<String>): AnnotatedString {
    val style = SpanStyle(color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Bold)
    return remember(text, words, style) {
        buildAnnotatedString {
            append(text)
            for (word in words) {
                var at = text.indexOf(word, ignoreCase = true)
                while (at >= 0) {
                    addStyle(style, at, at + word.length)
                    at = text.indexOf(word, at + word.length, ignoreCase = true)
                }
            }
        }
    }
}

/**
 * The second line of a row. The search also looks at texts that a row does not show. If the title does not
 * explain why the row is here, this line shows the place that does.
 */
private fun detail(words: List<String>, title: String, usual: String, others: List<String?>): String {
    val missing = words.firstOrNull { !title.contains(it, ignoreCase = true) } ?: return usual
    val found = (listOf(usual) + others.filterNotNull()).firstOrNull { it.contains(missing, ignoreCase = true) }
        ?: return usual
    val at = found.indexOf(missing, ignoreCase = true)
    if (at < EXCERPT_LEAD) return found
    val start = found.indexOf(' ', at - EXCERPT_LEAD).takeIf { it in 0 until at } ?: at
    return "…" + found.substring(start).trimStart()
}

private val DOCK_HEIGHT = 96.dp
private val OUTER_CORNER = 20.dp
private val INNER_CORNER = 4.dp
private const val EXCERPT_LEAD = 24
private const val SERVER_MS = 900L
private const val LATER_MS = 3000L

private object SearchData {
    private val pattern = LabData.history.first { it.errorPreview == null }

    private fun item(id: Long, age: String, title: String, answer: String) = pattern.copy(
        id = id,
        conversationId = id,
        turnCount = 1L,
        relativeTime = age,
        title = title,
        requestPreview = title,
        answerPreview = answer,
    )

    /** What the phone has at hand. */
    val recent: List<HistoryItem> = LabData.history.take(2) + listOf(
        item(401L, "5 hours ago", "Paint for the kitchen walls", "Two coats on 31 m² take about 7 litres."),
    ) + LabData.history.drop(2).take(1) + listOf(
        item(402L, "yesterday", "Repack the first-aid kit", "Plasters and the cold pack are missing."),
        item(403L, "yesterday", "Descale the coffee machine", "Done. The descaler is in the kitchen, top left."),
        item(404L, "2 days ago", "Find a train to Hamburg", "The ICE at 17:32 is direct and has seats left."),
    ) + LabData.history.drop(3) + listOf(
        item(405L, "4 days ago", "Make a 10 km training plan", "Three runs a week, one of them slow and long."),
        item(406L, "5 days ago", "Sort the photos from the lake", "Sorted into 4 albums. 38 were blurred."),
        item(407L, "last week", "Which oven fits a 60 cm niche?", "Any built-in one. The kitchen plan says 59.8 cm."),
        item(408L, "last week", "Cancel the gym membership", "The letter is ready. The notice period is one month."),
    )

    /** What only the server still has. */
    val older: List<HistoryItem> = listOf(
        item(501L, "last month", "More kitchen sockets", "He agreed to two more, next to the window."),
        item(502L, "2 months ago", "Kitchen tap below a low window", "One that folds down. Two models are 27 cm high."),
        item(503L, "3 months ago", "Compare the train passes", "The monthly one pays off from 12 rides."),
    )
}
