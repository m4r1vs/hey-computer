package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.QuestionAnswer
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
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.text.font.FontWeight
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
) {
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()

    val cachedFeed = remember(repository, enrollmentState.isEnrolled) {
        if (enrollmentState.isEnrolled) repository.cachedHistoryFeed.value else null
    }
    var activeThreads by remember { mutableStateOf(cachedFeed?.activeThreads.orEmpty()) }
    var historyItems by remember { mutableStateOf(cachedFeed?.items.orEmpty()) }
    var hasLoadedOnce by remember { mutableStateOf(cachedFeed != null) }
    var isRefreshing by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var isRevokedError by remember { mutableStateOf(false) }

    val loading = remember { Mutex() }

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
    val activeTurn by repository.activeTurn.collectAsStateWithLifecycle()
    LaunchedEffect(
        isVisible,
        isConnected,
        activeTurn?.turnId,
        activeTurn?.isStreaming,
        activeTurn?.pendingQuestion?.askedAtMs,
    ) {
        val isLive = isVisible && isConnected
        if (!hasLoadedOnce && !isLive) load(isAsked = false)
        while (isLive) {
            load(isAsked = false)
            delay(if (activeThreads.isEmpty()) IDLE_REFRESH_MS else ACTIVE_REFRESH_MS)
        }
    }

    val isRevoked = isRevokedError || enrollmentState.revoked || connectionState is WsConnectionState.Revoked

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            LargeTopAppBar(
                title = { Text(SharedCopy.shared.sections.conversations, fontFamily = Reforma1969FontFamily) },
                actions = {
                    ConnectionProblemBadge(connectionState = connectionState)
                    IconButton(onClick = onOpenSetup) {
                        Icon(
                            imageVector = Icons.Rounded.Settings,
                            contentDescription = "Setup",
                        )
                    }
                },
                scrollBehavior = scrollBehavior,
            )
        },
    ) { innerPadding ->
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
            Column(modifier = Modifier.fillMaxSize()) {
                when {
                    !hasLoadedOnce -> {
                        Box(
                            modifier = Modifier.fillMaxSize().padding(bottom = dockHeight()),
                            contentAlignment = Alignment.Center,
                        ) {
                            LateLoadingIndicator()
                        }
                    }

                    activeThreads.isEmpty() && historyItems.isEmpty() && errorMessage != null -> {
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(bottom = dockHeight())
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
                                .padding(bottom = dockHeight())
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
                        LazyColumn(
                            state = listState,
                            modifier = Modifier.fillMaxSize(),
                            contentPadding = remember(dockHeight) { AboveDock(16.dp, 8.dp, dockHeight) },
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            if (errorMessage != null) {
                                item(key = "error_banner") {
                                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                        StatusBanner(text = errorMessage!!, isError = true)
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
                }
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
            } else if (!thread.latestStatus.isNullOrBlank()) {
                Text(
                    text = thread.latestStatus,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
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

            if (!item.errorPreview.isNullOrBlank()) {
                StatusBanner(text = item.errorPreview, isError = true)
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
