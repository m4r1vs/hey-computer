package io.github.m4r1vs.heycomputer.ui.main

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.QuestionAnswer
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.SearchOff
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.net.DeviceRevokedException
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.components.LateLoadingIndicator
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.Reforma1969FontFamily
import io.github.m4r1vs.heycomputer.wire.HistoryActiveThread
import io.github.m4r1vs.heycomputer.wire.HistoryItem
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun ConversationsScreen(
    repository: HeyComputerBackend,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    /** On the screen of a resumed activity, not below a card. */
    isVisible: Boolean,
    dockHeight: () -> Dp,
    onOpenConversation: (id: Long, title: String) -> Unit,
    onOpenSetup: () -> Unit,
    searchRequestToken: Int = 0,
    onSearchActiveChanged: (Boolean) -> Unit = {},
) {
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val searchListState = rememberLazyListState()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val keyboard = LocalSoftwareKeyboardController.current

    val cachedFeed = remember(repository, enrollmentState.isEnrolled) {
        if (enrollmentState.isEnrolled) repository.cachedHistoryFeed.value else null
    }
    var activeThreads by remember { mutableStateOf(cachedFeed?.activeThreads.orEmpty()) }
    var historyItems by remember { mutableStateOf(cachedFeed?.items.orEmpty()) }
    var hasLoadedOnce by remember { mutableStateOf(cachedFeed != null) }
    var isRefreshing by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var isRevokedError by remember { mutableStateOf(false) }

    val startSearching = searchRequestToken > 0 && enrollmentState.isEnrolled
    var isSearching by rememberSaveable { mutableStateOf(startSearching) }
    var searchQuery by rememberSaveable { mutableStateOf("") }
    var searchActiveThreads by remember { mutableStateOf<List<HistoryActiveThread>>(emptyList()) }
    var searchHistoryItems by remember { mutableStateOf<List<HistoryItem>>(emptyList()) }
    var isSearchLoading by remember { mutableStateOf(false) }
    var searchError by remember { mutableStateOf<String?>(null) }
    var hasCompletedServerSearch by remember { mutableStateOf(false) }
    var lastConsumedSearchToken by rememberSaveable { mutableIntStateOf(if (startSearching) searchRequestToken else 0) }
    var focusRequests by remember { mutableIntStateOf(if (startSearching) 1 else 0) }
    var searchRefreshTick by remember { mutableIntStateOf(0) }

    val loading = remember { Mutex() }

    fun enterSearch() {
        isSearching = true
        focusRequests++
    }

    fun exitSearch() {
        keyboard?.hide()
        isSearching = false
        searchQuery = ""
        searchActiveThreads = emptyList()
        searchHistoryItems = emptyList()
        isSearchLoading = false
        searchError = null
        hasCompletedServerSearch = false
    }

    fun openConversation(id: Long, title: String) {
        if (isSearching) keyboard?.hide()
        onOpenConversation(id, title)
    }

    LaunchedEffect(searchRequestToken, enrollmentState.isEnrolled) {
        if (searchRequestToken > lastConsumedSearchToken && enrollmentState.isEnrolled) {
            lastConsumedSearchToken = searchRequestToken
            isSearching = true
            focusRequests++
        }
    }

    LaunchedEffect(enrollmentState.isEnrolled) {
        if (!enrollmentState.isEnrolled && isSearching) {
            exitSearch()
        }
    }

    LaunchedEffect(isSearching) {
        onSearchActiveChanged(isSearching)
    }

    LaunchedEffect(isVisible) {
        if (isVisible) {
            onSearchActiveChanged(isSearching)
        }
    }

    DisposableEffect(Unit) {
        onDispose { onSearchActiveChanged(false) }
    }

    // Gate by visibility so CardStack's PredictiveBackHandler wins while a thread is open above.
    BackHandler(enabled = isVisible && isSearching) {
        exitSearch()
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
        val wasAtTop = !listState.canScrollBackward
        repository.fetchHistoryFeed(limit = 50)
            .onSuccess { feed ->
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
        // The list keeps the item it shows at its top, which hides a new one above it.
        if (wasAtTop) listState.requestScrollToItem(0)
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

    // The server does not say when a list changes. This starts anew when the screen comes back, from
    // another app as well, when the connection does, and when a turn of this phone starts or ends.
    val isConnected = connectionState is WsConnectionState.Connected
    val isActiveSearch = isSearching && searchQuery.isNotBlank()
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

    LaunchedEffect(isSearching, searchQuery, isConnected, enrollmentState.isEnrolled, searchRefreshTick) {
        if (!isSearching) return@LaunchedEffect
        val trimmed = searchQuery.trim()
        if (trimmed.isEmpty()) {
            searchActiveThreads = emptyList()
            searchHistoryItems = emptyList()
            searchError = null
            isSearchLoading = false
            hasCompletedServerSearch = false
            return@LaunchedEffect
        }

        val localActive = filterActiveThreads(activeThreads, trimmed)
        val localHistory = filterHistoryItems(historyItems, trimmed)
        searchActiveThreads = localActive
        searchHistoryItems = localHistory
        searchError = null
        hasCompletedServerSearch = false
        searchListState.scrollToItem(0)

        if (!enrollmentState.isEnrolled) {
            isSearchLoading = false
            hasCompletedServerSearch = true
            return@LaunchedEffect
        }

        delay(SEARCH_DEBOUNCE_MS)
        isSearchLoading = true
        try {
            repository.fetchHistoryFeed(limit = 50, query = trimmed)
                .onSuccess { feed ->
                    searchActiveThreads = filterActiveThreads(feed.activeThreads, trimmed)
                    searchHistoryItems = feed.items
                    searchError = null
                    hasCompletedServerSearch = true
                }
                .onFailure { err ->
                    val currentLocalActive = filterActiveThreads(activeThreads, trimmed)
                    val currentLocalHistory = filterHistoryItems(historyItems, trimmed)
                    searchActiveThreads = currentLocalActive
                    searchHistoryItems = currentLocalHistory
                    val hasLocalMatches = currentLocalActive.isNotEmpty() || currentLocalHistory.isNotEmpty()
                    if (!hasLocalMatches || !isConnected) {
                        searchError = err.message ?: "Search failed"
                    }
                    if (err is DeviceRevokedException || enrollmentState.revoked) {
                        isRevokedError = true
                    }
                }
        } finally {
            isSearchLoading = false
        }
    }

    val isRevoked = isRevokedError || enrollmentState.revoked || connectionState is WsConnectionState.Revoked
    val displayedActiveThreads = if (isActiveSearch) {
        if (hasCompletedServerSearch) {
            searchActiveThreads
        } else {
            filterActiveThreads(activeThreads, searchQuery)
        }
    } else {
        activeThreads
    }
    val displayedHistoryItems = if (isActiveSearch) {
        if (hasCompletedServerSearch) {
            searchHistoryItems
        } else {
            filterHistoryItems(historyItems, searchQuery)
        }
    } else {
        historyItems
    }

    val searchInsets = WindowInsets.ime.union(WindowInsets.navigationBars)
    val searchBottomPadding = searchInsets.asPaddingValues().calculateBottomPadding()
    val defaultContentPadding = remember(dockHeight) { AboveDock(16.dp, 8.dp, dockHeight) }
    val listContentPadding = if (isSearching) {
        PaddingValues(
            start = 16.dp,
            top = 8.dp,
            end = 16.dp,
            bottom = searchBottomPadding + 16.dp,
        )
    } else {
        defaultContentPadding
    }
    val emptyAreaBottomModifier = if (isSearching) {
        Modifier.windowInsetsPadding(searchInsets)
    } else {
        Modifier.padding(bottom = dockHeight())
    }

    Scaffold(
        modifier = if (isSearching) Modifier else Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            if (isSearching) {
                SearchTopAppBar(
                    query = searchQuery,
                    onQueryChange = { searchQuery = it },
                    isLoading = isSearchLoading,
                    focusRequests = focusRequests,
                    onClose = ::exitSearch,
                )
            } else {
                LargeTopAppBar(
                    title = { Text(SharedCopy.shared.sections.conversations, fontFamily = Reforma1969FontFamily) },
                    actions = {
                        ConnectionProblemBadge(connectionState = connectionState)
                        if (enrollmentState.isEnrolled) {
                            IconButton(onClick = ::enterSearch) {
                                Icon(
                                    imageVector = Icons.Rounded.Search,
                                    contentDescription = "Search conversations",
                                )
                            }
                        }
                        IconButton(onClick = onOpenSetup) {
                            Icon(
                                imageVector = Icons.Rounded.Settings,
                                contentDescription = "Setup",
                            )
                        }
                    },
                    scrollBehavior = scrollBehavior,
                )
            }
        },
    ) { innerPadding ->
        val body: @Composable () -> Unit = {
            Column(modifier = Modifier.fillMaxSize()) {
                if (isActiveSearch) {
                    when {
                        displayedActiveThreads.isEmpty() && displayedHistoryItems.isEmpty() && searchError != null -> {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .then(emptyAreaBottomModifier)
                                    .padding(24.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    Text(
                                        text = searchError ?: "Search failed",
                                        style = MaterialTheme.typography.bodyLarge,
                                        color = MaterialTheme.colorScheme.error,
                                    )
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Button(onClick = { searchRefreshTick++ }) {
                                            Text("Retry")
                                        }
                                        if (isRevoked) {
                                            FilledTonalButton(onClick = onOpenSetup) {
                                                Text("Open Setup")
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        displayedActiveThreads.isEmpty() &&
                            displayedHistoryItems.isEmpty() &&
                            !isSearchLoading &&
                            (hasCompletedServerSearch || !enrollmentState.isEnrolled) -> {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .then(emptyAreaBottomModifier)
                                    .padding(24.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.SearchOff,
                                        contentDescription = null,
                                        modifier = Modifier.size(48.dp),
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    Text(
                                        text = "No matching conversations",
                                        style = MaterialTheme.typography.titleMedium,
                                    )
                                    Text(
                                        text = "Try a different search term.",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }

                        displayedActiveThreads.isEmpty() && displayedHistoryItems.isEmpty() -> {
                            Box(modifier = Modifier.fillMaxSize())
                        }

                        else -> {
                            ConversationsList(
                                listState = searchListState,
                                contentPadding = listContentPadding,
                                bannerError = searchError,
                                isRevoked = isRevoked,
                                activeThreads = displayedActiveThreads,
                                historyItems = displayedHistoryItems,
                                onOpenConversation = ::openConversation,
                                onOpenSetup = onOpenSetup,
                            )
                        }
                    }
                } else {
                    when {
                        !hasLoadedOnce -> {
                            Box(
                                modifier = Modifier.fillMaxSize().then(emptyAreaBottomModifier),
                                contentAlignment = Alignment.Center,
                            ) {
                                LateLoadingIndicator()
                            }
                        }

                        activeThreads.isEmpty() && historyItems.isEmpty() && errorMessage != null -> {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .then(emptyAreaBottomModifier)
                                    .padding(24.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    Text(
                                        text = errorMessage ?: "Unable to load conversations",
                                        style = MaterialTheme.typography.bodyLarge,
                                        color = MaterialTheme.colorScheme.error,
                                    )
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Button(onClick = { refresh() }) {
                                            Text("Retry")
                                        }
                                        if (isRevoked) {
                                            FilledTonalButton(onClick = onOpenSetup) {
                                                Text("Open Setup")
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        activeThreads.isEmpty() && historyItems.isEmpty() -> {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .then(emptyAreaBottomModifier)
                                    .padding(24.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Forum,
                                        contentDescription = null,
                                        modifier = Modifier.size(48.dp),
                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    Text(
                                        text = SharedCopy.shared.empty.conversations,
                                        style = MaterialTheme.typography.titleMedium,
                                    )
                                    Text(
                                        text = "Ask something below, or hold the side button.",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }

                        else -> {
                            ConversationsList(
                                listState = listState,
                                contentPadding = listContentPadding,
                                bannerError = errorMessage,
                                isRevoked = isRevoked,
                                activeThreads = activeThreads,
                                historyItems = historyItems,
                                onOpenConversation = ::openConversation,
                                onOpenSetup = onOpenSetup,
                            )
                        }
                    }
                }
            }
        }

        if (isSearching) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(top = innerPadding.calculateTopPadding()),
            ) {
                body()
            }
        } else {
            val pull = rememberPullToRefreshState()
            PullToRefreshBox(
                isRefreshing = isRefreshing,
                onRefresh = { refresh() },
                state = pull,
                indicator = {
                    PullToRefreshDefaults.LoadingIndicator(
                        state = pull,
                        isRefreshing = isRefreshing,
                        modifier = Modifier.align(Alignment.TopCenter),
                    )
                },
                modifier = Modifier
                    .fillMaxSize()
                    .padding(top = innerPadding.calculateTopPadding()),
            ) {
                body()
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SearchTopAppBar(
    query: String,
    onQueryChange: (String) -> Unit,
    isLoading: Boolean,
    focusRequests: Int,
    onClose: () -> Unit,
) {
    val focusRequester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current

    LaunchedEffect(focusRequests) {
        if (focusRequests > 0) {
            // Wait one frame so the text field is attached before requesting IME focus.
            withFrameNanos {}
            try {
                focusRequester.requestFocus()
                keyboard?.show()
            } catch (_: IllegalStateException) {
                // The search bar left composition before focus could be granted.
            }
        }
    }

    Column {
        TopAppBar(
            navigationIcon = {
                IconButton(onClick = onClose) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                        contentDescription = "Close search",
                    )
                }
            },
            title = {
                BasicTextField(
                    value = query,
                    onValueChange = onQueryChange,
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyLarge.copy(
                        color = MaterialTheme.colorScheme.onSurface,
                    ),
                    cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusRequester(focusRequester),
                    decorationBox = { innerTextField ->
                        Box(
                            modifier = Modifier.fillMaxWidth(),
                            contentAlignment = Alignment.CenterStart,
                        ) {
                            if (query.isEmpty()) {
                                Text(
                                    text = "Search conversations…",
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            innerTextField()
                        }
                    },
                )
            },
            actions = {
                if (query.isNotEmpty()) {
                    IconButton(
                        onClick = {
                            onQueryChange("")
                            try {
                                focusRequester.requestFocus()
                                keyboard?.show()
                            } catch (_: IllegalStateException) {
                                // Best-effort refocus after clearing.
                            }
                        },
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "Clear search",
                        )
                    }
                }
            },
        )
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(2.dp),
        ) {
            if (isLoading) {
                LinearProgressIndicator(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(2.dp),
                )
            }
        }
    }
}

@Composable
private fun ConversationsList(
    listState: LazyListState,
    contentPadding: PaddingValues,
    bannerError: String?,
    isRevoked: Boolean,
    activeThreads: List<HistoryActiveThread>,
    historyItems: List<HistoryItem>,
    onOpenConversation: (id: Long, title: String) -> Unit,
    onOpenSetup: () -> Unit,
) {
    LazyColumn(
        state = listState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = contentPadding,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (bannerError != null) {
            item(key = "error_banner") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    StatusBanner(text = bannerError, isError = true)
                    if (isRevoked) {
                        FilledTonalButton(onClick = onOpenSetup) {
                            Text("Open Setup")
                        }
                    }
                }
            }
        }

        if (activeThreads.isNotEmpty()) {
            item(key = "header_active") {
                SectionHeader(
                    title = SharedCopy.shared.sections.activeConversations,
                    count = activeThreads.size,
                )
            }
            items(
                items = activeThreads,
                key = { "active_${it.conversationId}_${it.id}" },
            ) { thread ->
                ActiveThreadCard(
                    thread = thread,
                    onClick = { onOpenConversation(thread.conversationId, thread.title) },
                )
            }
        }

        if (historyItems.isNotEmpty()) {
            item(key = "header_history") {
                SectionHeader(
                    title = "History",
                    count = historyItems.size,
                )
            }
            items(
                items = historyItems,
                key = { "history_${it.conversationId}_${it.id}" },
            ) { item ->
                HistoryItemCard(
                    item = item,
                    onClick = { onOpenConversation(item.conversationId, item.title) },
                )
            }
        }
    }
}

@Composable
private fun SectionHeader(
    title: String,
    count: Int,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 4.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
        ) {
            Text(
                text = count.toString(),
                style = MaterialTheme.typography.labelSmall,
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
            )
        }
    }
}

@Composable
private fun ActiveThreadCard(
    thread: HistoryActiveThread,
    onClick: () -> Unit,
) {
    val statusContainer = when (thread.status) {
        TurnStatus.NEEDS_ATTENTION -> MaterialTheme.colorScheme.tertiaryContainer
        TurnStatus.RUNNING -> MaterialTheme.colorScheme.primaryContainer
        else -> MaterialTheme.colorScheme.surfaceContainerHighest
    }
    val statusContent = when (thread.status) {
        TurnStatus.NEEDS_ATTENTION -> MaterialTheme.colorScheme.onTertiaryContainer
        TurnStatus.RUNNING -> MaterialTheme.colorScheme.onPrimaryContainer
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }

    Card(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.Large,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        ),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    shape = CircleShape,
                    color = statusContainer,
                ) {
                    Text(
                        text = thread.status.label,
                        style = MaterialTheme.typography.labelSmall,
                        color = statusContent,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                    )
                }
                Text(
                    text = formatElapsed(thread.elapsedSecs),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            Text(
                text = thread.title.ifBlank { thread.request.ifBlank { "Conversation #${thread.conversationId}" } },
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Medium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )

            val pending = thread.pendingQuestion
            if (pending != null) {
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    shape = ShapeDefaults.Medium,
                    color = MaterialTheme.colorScheme.tertiaryContainer,
                ) {
                    Row(
                        modifier = Modifier.padding(10.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.QuestionAnswer,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onTertiaryContainer,
                            modifier = Modifier.size(18.dp),
                        )
                        Text(
                            text = pending.question,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onTertiaryContainer,
                            maxLines = 3,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            } else {
                val latestStatus = thread.latestStatus
                if (!latestStatus.isNullOrBlank()) {
                    Text(
                        text = latestStatus,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
private fun HistoryItemCard(
    item: HistoryItem,
    onClick: () -> Unit,
) {
    Card(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.Large,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = item.relativeTime.ifBlank { item.createdLocal },
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHighest,
                ) {
                    val label = if (item.turnCount == 1L) "1 turn" else "${item.turnCount} turns"
                    Text(
                        text = label,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                    )
                }
            }

            Text(
                text = item.title.ifBlank { "Conversation #${item.conversationId}" },
                style = MaterialTheme.typography.titleMedium,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )

            if (item.requestPreview.isNotBlank()) {
                Text(
                    text = item.requestPreview,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            if (item.answerPreview.isNotBlank()) {
                Spacer(modifier = Modifier.height(2.dp))
                Text(
                    text = item.answerPreview,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurface,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            val errorPreview = item.errorPreview
            if (!errorPreview.isNullOrBlank()) {
                StatusBanner(text = errorPreview, isError = true)
            }
        }
    }
}

internal val TurnStatus.label: String
    get() = when (this) {
        TurnStatus.NEEDS_ATTENTION -> SharedCopy.shared.turn.needsInput
        else -> name.lowercase().replaceFirstChar(Char::uppercase)
    }

private fun formatElapsed(secs: Long): String {
    val safe = secs.coerceAtLeast(0L)
    val mins = safe / 60L
    val rem = safe % 60L
    return if (mins > 0L) {
        "${mins}m ${rem.toString().padStart(2, '0')}s"
    } else {
        "${rem}s"
    }
}

private const val MIN_REFRESH_MS = 700L
private const val ACTIVE_REFRESH_MS = 4_000L
private const val IDLE_REFRESH_MS = 30_000L
private const val SEARCH_DEBOUNCE_MS = 220L
