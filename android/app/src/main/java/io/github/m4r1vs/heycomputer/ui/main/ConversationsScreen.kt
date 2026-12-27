package io.github.m4r1vs.heycomputer.ui.main

import android.os.SystemClock
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.pulltorefresh.pullToRefresh
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material.icons.rounded.Search
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.net.DeviceRevokedException
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.components.LateLoadingIndicator
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.rememberMascotState
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * The first screen: what is going on and what is done, and the [search] in it.
 *
 * There is one list for all of it. A search only takes rows out of it and puts others in, so that each of them
 * stays the same row, and the list its place.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun ConversationsScreen(
    repository: HeyComputerBackend,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    search: ConversationsBarState,
    isVisible: Boolean,
    dock: ComposerDock,
    /** What is written in the input bar. */
    draft: String,
    onDraft: (String) -> Unit,
    onOpenConversation: (id: Long, title: String) -> Unit,
    onOpenSetup: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val keyboard = LocalSoftwareKeyboardController.current
    val haptics = LocalHapticFeedback.current
    val motion = MaterialTheme.motionScheme

    val cachedFeed = remember(repository, enrollmentState.isEnrolled) {
        if (enrollmentState.isEnrolled) repository.cachedHistoryFeed.value else null
    }
    var activeThreads by remember { mutableStateOf(cachedFeed?.activeThreads.orEmpty()) }
    var historyItems by remember { mutableStateOf(cachedFeed?.items.orEmpty()) }
    // When each turn started, and what was answered here that the feed does not know of yet.
    var starts by remember {
        mutableStateOf(settleStarts(emptyMap(), activeThreads, SystemClock.elapsedRealtime()))
    }
    var answers by remember { mutableStateOf(emptyMap<QuestionKey, GivenAnswer>()) }
    var hasLoadedOnce by remember { mutableStateOf(cachedFeed != null) }
    var isRefreshing by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var isRevokedError by remember { mutableStateOf(false) }

    var searchActiveThreads by remember { mutableStateOf<List<HistoryActiveThread>>(emptyList()) }
    var searchHistoryItems by remember { mutableStateOf<List<HistoryItem>>(emptyList()) }
    // The last query with an answer, of whatever kind. It is not another one in the pause before the server is asked.
    var settledQuery by remember { mutableStateOf<String?>(null) }
    var searchError by remember { mutableStateOf<String?>(null) }
    // The one that the results above belong to.
    var foundQuery by remember { mutableStateOf<String?>(null) }
    var searchRefreshTick by remember { mutableIntStateOf(0) }

    val loading = remember { Mutex() }
    val query = search.query.trim()

    fun openConversation(id: Long, title: String) {
        if (search.isSearching) keyboard?.hide()
        onOpenConversation(id, title)
    }

    /** One that nobody asked for is silent if it fails, unless there is nothing to show instead. */
    suspend fun load(isAsked: Boolean) = loading.withLock {
        if (!enrollmentState.isEnrolled) {
            errorMessage = if (enrollmentState.revoked) {
                "Device certificate was revoked."
            } else {
                "Device is not enrolled."
            }
            isRevokedError = enrollmentState.revoked
            hasLoadedOnce = true
            return@withLock
        }
        repository.fetchHistoryFeed(limit = 50)
            .onSuccess { feed ->
                starts = settleStarts(starts, feed.activeThreads, SystemClock.elapsedRealtime())
                answers = answers.stillOpenIn(feed.activeThreads)
                activeThreads = feed.activeThreads
                historyItems = feed.items
                errorMessage = null
                isRevokedError = false
            }
            .onFailure { err ->
                val isRevokedNow = err is DeviceRevokedException || enrollmentState.revoked
                if (isAsked || isRevokedNow || activeThreads.isEmpty() && historyItems.isEmpty()) {
                    errorMessage = err.message ?: "Failed to load conversations"
                    isRevokedError = isRevokedNow
                }
            }
        hasLoadedOnce = true
    }

    fun refresh() {
        if (isRefreshing) return
        isRefreshing = true
        scope.launch {
            // A quick answer would only make the indicator flicker.
            val shownLongEnough = launch { delay(MIN_REFRESH_MS) }
            load(isAsked = true)
            shownLongEnough.join()
            isRefreshing = false
        }
    }

    fun answer(question: QuestionKey, isYes: Boolean) {
        val given = answers[question]
        if (given != null && given !is GivenAnswer.Failed) return
        if (enrollmentState.hapticsEnabled) haptics.performHapticFeedback(HapticFeedbackType.Confirm)
        answers += question to GivenAnswer.Sending(isYes)
        // Not in the row: that is gone when it is scrolled away.
        scope.launch {
            val result = repository.answerQuestion(question.conversationId, if (isYes) "yes" else "no")
            if (result.isSuccess) {
                answers += question to GivenAnswer.Accepted(isYes)
                load(isAsked = false)
                return@launch
            }
            // It may have failed because the question was answered on another device.
            load(isAsked = false)
            if (activeThreads.any { it.questionKey() == question }) {
                val message = result.exceptionOrNull()?.message ?: "Failed to submit answer"
                answers += question to GivenAnswer.Failed(isYes, message)
            } else {
                answers += question to GivenAnswer.TooLate
                delay(NOTE_MS)
                answers -= question
            }
        }
    }

    // The server does not say when a list changes. This starts anew when the screen comes back, from
    // another app as well, when the connection does, and when a turn of this phone starts or ends.
    val isConnected = connectionState is WsConnectionState.Connected
    val isActiveSearch = query.isNotEmpty()
    val isSearchLoading = isActiveSearch && settledQuery != query
    val activeTurn by repository.activeTurn.collectAsStateWithLifecycle()
    LaunchedEffect(
        isVisible,
        isConnected,
        isActiveSearch,
        activeTurn?.turnId,
        activeTurn?.isStreaming,
        activeTurn?.pendingQuestion?.askedAtMs,
    ) {
        // Avoid competing with server search requests while filtering a query.
        if (isActiveSearch) return@LaunchedEffect
        val isLive = isVisible && isConnected
        if (!hasLoadedOnce && !isLive) load(isAsked = false)
        while (isLive) {
            load(isAsked = false)
            delay(if (activeThreads.isEmpty()) IDLE_REFRESH_MS else ACTIVE_REFRESH_MS)
        }
    }

    LaunchedEffect(query, isConnected, enrollmentState.isEnrolled, searchRefreshTick) {
        settledQuery = null
        searchError = null
        foundQuery = null
        if (query.isEmpty()) {
            searchActiveThreads = emptyList()
            searchHistoryItems = emptyList()
            return@LaunchedEffect
        }
        if (!enrollmentState.isEnrolled) {
            settledQuery = query
            return@LaunchedEffect
        }

        delay(SEARCH_DEBOUNCE_MS)
        repository.fetchHistoryFeed(limit = 50, query = query)
            .onSuccess { feed ->
                searchActiveThreads = filterActiveThreads(feed.activeThreads, query)
                searchHistoryItems = feed.items
                foundQuery = query
            }
            .onFailure { err ->
                val hasLocalMatches = filterActiveThreads(activeThreads, query).isNotEmpty() ||
                    filterHistoryItems(historyItems, query).isNotEmpty()
                if (!hasLocalMatches || !isConnected) {
                    searchError = err.message ?: "Search failed"
                }
                if (err is DeviceRevokedException || enrollmentState.revoked) {
                    isRevokedError = true
                }
            }
        settledQuery = query
    }

    val conversations = remember(activeThreads, historyItems, answers, starts) {
        listConversations(activeThreads, historyItems, answers, starts)
    }
    val hasAnswer = isActiveSearch && foundQuery == query
    val matches = remember(conversations, query, hasAnswer, searchActiveThreads, searchHistoryItems) {
        when {
            !isActiveSearch -> conversations
            hasAnswer -> listConversations(searchActiveThreads, searchHistoryItems, answers, starts)
            // What the phone knows is there at once, with what the server found for the letters before: such a row
            // would otherwise go and come back with each letter.
            else -> listConversations(
                filterActiveThreads(activeThreads, query),
                filterHistoryItems(historyItems + searchHistoryItems, query),
                answers,
                starts,
            )
        }
    }
    val filter = search.filter
    val shown = remember(matches, filter) { if (filter == null) matches else matches.filter(filter::finds) }
    val words = remember(query) { queryTokens(query) }

    val isRevoked = isRevokedError || enrollmentState.revoked || connectionState is WsConnectionState.Revoked
    val error = if (isActiveSearch) searchError else errorMessage
    val lastNotice = remember { arrayOf<ListNotice?>(null) }
    val notice = when {
        shown.isNotEmpty() -> null
        isActiveSearch && searchError != null -> ListNotice.SEARCH_FAILED
        // The edge of the bar says that there may be more. Nobody goes and comes back for each letter.
        isSearchLoading -> lastNotice[0]?.takeIf { it == ListNotice.NOTHING_FOUND }
        !hasLoadedOnce -> ListNotice.LOADING
        conversations.isEmpty() && !isActiveSearch -> if (error != null) ListNotice.FAILED else ListNotice.EMPTY
        matches.isNotEmpty() -> ListNotice.FILTERED_OUT
        else -> ListNotice.NOTHING_FOUND
    }
    SideEffect { lastNotice[0] = notice }

    fun showQuestion() {
        // It is the first row, below the banner if there is one.
        scope.launch { listState.animateToTop(scrollBehavior.state, motion.defaultSpatialSpec()) }
    }

    SearchedList(search, listState, scrollBehavior)
    val pull = rememberPullToRefreshState()
    Scaffold(
        // The bar is inside: a list that is pulled down first gets its header back.
        modifier = Modifier
            .pullToRefresh(
                isRefreshing = isRefreshing,
                state = pull,
                enabled = !search.isSearching,
                onRefresh = ::refresh,
            )
            .nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            ConversationsBar(
                state = search,
                scrollBehavior = scrollBehavior,
                isLoading = isSearchLoading,
                filters = ConversationFilter.offered(conversations, filter),
                canSearch = enrollmentState.isEnrolled,
                isActive = isVisible,
                onOpenSetup = onOpenSetup,
                connection = { ConnectionProblemBadge(connectionState = connectionState) },
                onShowQuestion = if (conversations.any(ConversationFilter.NEEDS_INPUT::finds)) ::showQuestion else null,
                summary = {
                    // It claims nothing about a list that is not there, but keeps its place for when it is.
                    if (conversations.isEmpty()) Text("") else ConversationSummary(conversations)
                },
            )
        },
    ) { bar ->
        val insets = WindowInsets.ime.union(WindowInsets.navigationBars).asPaddingValues()
        fun between(sides: Dp) = BetweenBars(sides, bar, insets, { dock.height }, { search.progress })
        val padding = remember(bar, insets, dock, search) { between(16.dp) }
        val wholeWidth = remember(bar, insets, dock, search) { between(0.dp) }
        Box(Modifier.fillMaxSize()) {
            // Also when it is empty: it can still be pulled, and the last rows fade out of it.
            ConversationList(
                conversations = shown,
                contentPadding = padding,
                isVisible = isVisible,
                onOpen = { openConversation(it.id, it.title) },
                onAnswer = ::answer,
                words = words,
                question = query to filter,
                listState = listState,
                banner = error?.takeIf { shown.isNotEmpty() }?.let { { ErrorBanner(it, isRevoked, onOpenSetup) } },
            )
            // Those of Computer itself are one place, so that it is the same mascot in both.
            val place = if (notice?.isGreeting == true) ListNotice.EMPTY else notice
            Crossfade(place, animationSpec = motion.defaultEffectsSpec(), label = "notice") { current ->
                if (current == ListNotice.EMPTY) {
                    Greeting(
                        search = search,
                        isSearchedFor = notice == ListNotice.NOTHING_FOUND,
                        isShown = notice?.isGreeting == true,
                        dock = dock,
                        draft = draft,
                        onDraft = onDraft,
                        isVisible = isVisible,
                        modifier = Modifier.fillMaxSize().padding(wholeWidth),
                    )
                } else if (current != null) {
                    Box(Modifier.fillMaxSize().padding(padding).padding(8.dp), Alignment.Center) {
                        when (current) {
                            ListNotice.LOADING -> LateLoadingIndicator()

                            ListNotice.FAILED -> LoadingFailed(
                                message = errorMessage ?: "Unable to load conversations",
                                isRevoked = isRevoked,
                                onRetry = ::refresh,
                                onOpenSetup = onOpenSetup,
                            )

                            ListNotice.SEARCH_FAILED -> LoadingFailed(
                                message = searchError ?: "Search failed",
                                isRevoked = isRevoked,
                                onRetry = { searchRefreshTick++ },
                                onOpenSetup = onOpenSetup,
                            )

                            ListNotice.FILTERED_OUT -> FilteredOut(filter.takeIf { query.isEmpty() })

                            ListNotice.EMPTY, ListNotice.NOTHING_FOUND -> Unit
                        }
                    }
                }
            }
            PullToRefreshDefaults.LoadingIndicator(
                state = pull,
                isRefreshing = isRefreshing,
                modifier = Modifier.align(Alignment.TopCenter).padding(bar),
            )
        }
    }
}

/** Computer itself, where there is nothing to list. It sees what happens on the whole screen while it [isShown]. */
@Composable
private fun Greeting(
    search: ConversationsBarState,
    isSearchedFor: Boolean,
    isShown: Boolean,
    dock: ComposerDock,
    draft: String,
    onDraft: (String) -> Unit,
    isVisible: Boolean,
    modifier: Modifier,
) {
    val mascot = rememberMascotState(sideways = 0.7f)
    if (isShown && isVisible) {
        DisposableEffect(dock, mascot) {
            dock.watcher = mascot
            onDispose { dock.watcher = null }
        }
    }
    // While it fades, it still says what it said.
    var searched by remember { mutableStateOf<String?>(null) }
    if (isShown) searched = search.query.trim().takeIf { isSearchedFor }
    ConversationsGreeting(
        draft = draft,
        onSuggest = {
            onDraft(it)
            search.close()
        },
        query = searched,
        onAskInstead = {
            // After what is already written there, if there is something.
            val written = draft.trimEnd()
            onDraft(if (written.isEmpty()) "$it " else "$written $it ")
            search.close()
        },
        onClearSearch = search::clear,
        mascot = mascot,
        isVisible = isVisible,
        caret = { if (search.isSearching) search.caret() else dock.caret },
        modifier = modifier,
    )
}

/**
 * Lets the list scroll behind both bars, but begin and end between them. The one at the bottom leaves while the
 * search opens, and then the list ends above the keyboard. Read while measuring, as all of it moves.
 */
private class BetweenBars(
    private val sides: Dp,
    private val bar: PaddingValues,
    private val insets: PaddingValues,
    private val dockHeight: () -> Dp,
    private val searchProgress: () -> Float,
) : PaddingValues {
    override fun calculateLeftPadding(layoutDirection: LayoutDirection): Dp = sides
    override fun calculateRightPadding(layoutDirection: LayoutDirection): Dp = sides
    override fun calculateTopPadding(): Dp = bar.calculateTopPadding() + 4.dp
    override fun calculateBottomPadding(): Dp = maxOf(
        insets.calculateBottomPadding() + 16.dp,
        dockHeight() * (1f - searchProgress().coerceIn(0f, 1f)) + 8.dp,
    )
}

@Composable
private fun ErrorBanner(text: String, isRevoked: Boolean, onOpenSetup: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        StatusBanner(text = text, isError = true)
        if (isRevoked) {
            FilledTonalButton(onClick = onOpenSetup) {
                Text("Open Setup")
            }
        }
    }
}

internal val TurnStatus.label: String
    get() = when (this) {
        TurnStatus.NEEDS_ATTENTION -> SharedCopy.shared.turn.needsInput
        else -> name.lowercase().replaceFirstChar(Char::uppercase)
    }

private const val MIN_REFRESH_MS = 700L
private const val ACTIVE_REFRESH_MS = 4_000L
private const val IDLE_REFRESH_MS = 30_000L
private const val SEARCH_DEBOUNCE_MS = 220L

/** How long a row says that its question was already answered. */
private const val NOTE_MS = 4_000L

