package io.github.m4r1vs.heycomputer.ui.main

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.markdown.AssistantMarkdown
import io.github.m4r1vs.heycomputer.markdown.MarkdownDocuments
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.components.ThinkingWave
import io.github.m4r1vs.heycomputer.ui.composer.ComposerCancel
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlinx.coroutines.launch

@OptIn(
    ExperimentalMaterial3Api::class,
    ExperimentalMaterial3ExpressiveApi::class,
)
@Composable
internal fun ThreadDetailScreen(
    conversationId: Long?,
    initialTitle: String?,
    /** Its first turn was started just before, so there is one to show although it has no ID yet. */
    isJustStarted: Boolean,
    repository: HeyComputerBackend,
    dock: ComposerDock,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    onNavigateBack: () -> Unit,
    onOpenSetup: () -> Unit,
    haptics: HapticsPlayer = NoOpHapticsPlayer,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val activeTurn by repository.activeTurn.collectAsStateWithLifecycle()

    var effectiveConversationId by rememberSaveable(conversationId) { mutableStateOf(conversationId) }
    var startedNewTurnHere by rememberSaveable(conversationId) { mutableStateOf(isJustStarted) }
    var title by rememberSaveable(conversationId) { mutableStateOf(initialTitle) }
    var attachedHere by remember(conversationId) { mutableStateOf(false) }
    var unfinishedTurnId by remember(conversationId) { mutableStateOf<Long?>(null) }

    var loaded by remember(conversationId) { mutableStateOf(LoadedTurns()) }
    val turns = loaded.turns
    // So that a recreated activity finds the turn it was scrolled to.
    var loadedCount by rememberSaveable(conversationId) { mutableStateOf(0) }
    LaunchedEffect(turns.size) { if (turns.isNotEmpty()) loadedCount = turns.size }
    var isLoadingOlder by remember(conversationId) { mutableStateOf(false) }
    var olderFailed by remember(conversationId) { mutableStateOf(false) }
    var isLoading by remember(conversationId) { mutableStateOf(effectiveConversationId != null) }
    var loadError by remember(conversationId) { mutableStateOf<String?>(null) }

    var questionActionError by remember { mutableStateOf<String?>(null) }
    var isSubmittingQuestion by remember { mutableStateOf(false) }
    var isCancelling by remember { mutableStateOf(false) }

    var wasStreaming by remember(conversationId) { mutableStateOf(false) }
    var lastCelebratedTurnId by remember(conversationId) { mutableStateOf(-1L) }
    var lastQuestionKey by remember(conversationId) { mutableStateOf<Pair<Long?, Long>?>(null) }

    // The assistant overlay shows a running active turn instead of listening, so a turn that was only
    // watched here must not stay the active one.
    DisposableEffect(conversationId) {
        onDispose {
            val watched = repository.activeTurn.value
            if (attachedHere && !startedNewTurnHere && watched?.conversationId == effectiveConversationId) {
                repository.clearActiveTurn()
            }
        }
    }

    // Track conversation ID assigned to a newly started thread.
    LaunchedEffect(activeTurn?.conversationId, startedNewTurnHere) {
        val liveConvId = activeTurn?.conversationId
        if (effectiveConversationId == null && startedNewTurnHere && liveConvId != null) {
            effectiveConversationId = liveConvId
        }
    }

    // A conversation holds completed turns only; an unfinished one is listed in the history feed.
    suspend fun followUnfinishedTurn(targetId: Long) {
        val unfinished = repository.fetchHistoryFeed(limit = 1).getOrNull()
            ?.activeThreads
            ?.firstOrNull { it.conversationId == targetId }
        unfinishedTurnId = unfinished?.id
        if (unfinished == null) return
        if (title == null) title = unfinished.title

        val live = repository.activeTurn.value?.takeIf { it.isStreaming }
        val alreadyFollowed = live != null && (
            startedNewTurnHere || live.turnId == unfinished.id || live.conversationId == targetId
            )
        if (alreadyFollowed) return
        if (unfinished.status == TurnStatus.QUEUED) {
            // The server refuses to attach to a turn that has not started.
            val queued = repository.fetchTurn(unfinished.id).getOrNull() ?: return
            loaded = loaded.copy(turns = loaded.turns.filterNot { it.id == queued.id } + queued)
        } else {
            attachedHere = true
            repository.attachToConversation(targetId)
        }
    }

    fun loadConversation(targetId: Long) {
        isLoading = true
        loadError = null
        scope.launch {
            val limit = if (loaded.turns.isEmpty()) loadedCount.toLong() else 0L
            repository.fetchConversation(targetId, limit = limit.coerceAtLeast(LoadedTurns.PAGE_SIZE))
                .onSuccess { fetched ->
                    loaded = loaded.withNewest(fetched)
                    followUnfinishedTurn(targetId)
                    // Opened from a notification. The id is that of the thread's first turn.
                    if (title == null) {
                        val first = fetched.turns.firstOrNull { it.id == targetId }
                            ?: repository.fetchTurn(targetId).getOrNull()
                        title = first?.request?.let(::threadTitle)
                    }
                }
                .onFailure { err ->
                    loadError = err.message ?: "Failed to load conversation"
                }
            isLoading = false
        }
    }

    fun loadOlder() {
        val targetId = effectiveConversationId ?: return
        val first = loaded.turns.firstOrNull()?.id ?: return
        if (isLoadingOlder) return
        isLoadingOlder = true
        olderFailed = false
        scope.launch {
            repository.fetchConversation(targetId, before = first)
                .onSuccess { page ->
                    // Unless the thread was loaded anew meanwhile.
                    if (loaded.turns.firstOrNull()?.id == first) {
                        loaded = loaded.withOlder(page)
                        // The list keeps the item at its top where it is. If that is the indicator, the
                        // turns would move away below it.
                        if (listState.firstVisibleItemIndex == 0) {
                            val indicator = if (page.hasMore) 1 else 0
                            val offset = listState.layoutInfo.visibleItemsInfo
                                .firstOrNull { it.index == 1 }?.offset ?: 0
                            listState.requestScrollToItem(indicator + page.turns.size, -offset)
                        }
                    }
                }
                .onFailure { olderFailed = true }
            isLoadingOlder = false
        }
    }

    LaunchedEffect(conversationId) {
        val targetId = effectiveConversationId
        if (targetId != null) {
            loadConversation(targetId)
        } else if (!startedNewTurnHere) {
            val currentLive = activeTurn
            if (currentLive != null && currentLive.conversationId != null) {
                repository.clearActiveTurn()
            }
            loaded = LoadedTurns()
            isLoading = false
        }
    }

    // The thread opens at its end, and is read upwards from there.
    LaunchedEffect(turns) { MarkdownDocuments.preload(turns.map { it.answer }.asReversed()) }

    val matchingActiveTurn: ActiveTurnSnapshot? = activeTurn?.takeIf { snapshot ->
        when {
            effectiveConversationId != null -> snapshot.conversationId == effectiveConversationId ||
                (snapshot.turnId != null && snapshot.turnId == unfinishedTurnId) ||
                (startedNewTurnHere && snapshot.conversationId == null)
            else -> startedNewTurnHere
        }
    }

    // Refresh persisted turns once a live turn finishes so the authoritative record replaces the snapshot.
    LaunchedEffect(matchingActiveTurn?.isCompleted, matchingActiveTurn?.turnId, effectiveConversationId) {
        val targetId = effectiveConversationId
        if (targetId != null && matchingActiveTurn?.isCompleted == true) {
            repository.fetchConversation(targetId)
                .onSuccess { loaded = loaded.withNewest(it) }
        }
    }

    // The turn ended between the feed and the attach: its answer is in the conversation by now, and the
    // refusal is no error to show.
    val attachRefused = attachedHere && matchingActiveTurn != null && !matchingActiveTurn.isStreaming &&
        matchingActiveTurn.turnId == null && !matchingActiveTurn.isRevoked
    LaunchedEffect(attachRefused) {
        val targetId = effectiveConversationId
        if (attachRefused && targetId != null) {
            // Fetched first: clearing the turn restarts this effect.
            repository.fetchConversation(targetId).onSuccess { loaded = loaded.withNewest(it) }
            attachedHere = false
            repository.clearActiveTurn()
        }
    }

    LaunchedEffect(
        matchingActiveTurn?.isStreaming,
        matchingActiveTurn?.isCompleted,
        matchingActiveTurn?.turnId,
        matchingActiveTurn?.pendingQuestion?.askedAtMs,
    ) {
        val snap = matchingActiveTurn ?: return@LaunchedEffect
        if (snap.isStreaming) {
            wasStreaming = true
        }
        if (snap.isCompleted && wasStreaming) {
            val completedTurnId = snap.turnId ?: 0L
            if (completedTurnId != lastCelebratedTurnId) {
                lastCelebratedTurnId = completedTurnId
                wasStreaming = false
                haptics.play(HapticCue.MESSAGE_RECEIVED)
            }
        }
        val pending = snap.pendingQuestion
        if (pending != null) {
            val qKey = snap.turnId to pending.askedAtMs
            if (qKey != lastQuestionKey) {
                lastQuestionKey = qKey
                haptics.play(HapticCue.QUESTION_ASKED)
            }
        }
    }

    val showLiveSnapshot = matchingActiveTurn != null && !attachRefused && (
        matchingActiveTurn.isStreaming ||
            matchingActiveTurn.pendingQuestion != null ||
            matchingActiveTurn.errorMessage != null ||
            matchingActiveTurn.isRevoked ||
            (matchingActiveTurn.streamedMarkdown.isNotBlank() &&
                turns.none { it.id == matchingActiveTurn.turnId && it.answer == matchingActiveTurn.streamedMarkdown })
        )

    // Only for a new last turn: scrolling on every chunk would take a reader back to the start of the
    // answer. A thread opens at its last turn, and is not scrolled again when the activity is recreated.
    val lastItem = when {
        showLiveSnapshot -> matchingActiveTurn.turnId ?: PENDING_TURN
        else -> turns.lastOrNull()?.id
    }
    var scrolledTo by rememberSaveable(conversationId) { mutableStateOf<Long?>(null) }
    LaunchedEffect(lastItem) {
        if (lastItem == null || lastItem == scrolledTo) return@LaunchedEffect
        val index = turns.size - (if (showLiveSnapshot) 0 else 1) + (if (loaded.hasMore) 1 else 0)
        if (scrolledTo == null) listState.scrollToItem(index) else listState.animateScrollToItem(index)
        scrolledTo = lastItem
    }

    // Not before the thread is at its end: a new list starts at its top.
    val canLoadOlder = loaded.hasMore && scrolledTo != null
    LaunchedEffect(canLoadOlder) {
        if (!canLoadOlder) return@LaunchedEffect
        snapshotFlow {
            listState.firstVisibleItemIndex < LOAD_OLDER_WITHIN && !isLoadingOlder && !olderFailed
        }.collect { isDue -> if (isDue) loadOlder() }
    }

    val cancellable = matchingActiveTurn?.takeIf { it.isStreaming }
    val input = ThreadInput(
        isReply = effectiveConversationId != null,
        cancel = cancellable?.let { running ->
            ComposerCancel(isReady = running.turnId != null && !isCancelling) {
                val turnId = running.turnId ?: return@ComposerCancel
                isCancelling = true
                scope.launch {
                    repository.cancelTurn(turnId)
                    isCancelling = false
                }
            }
        },
        onSend = { prompt, source ->
            // The first turn of a thread may still be running; its id is the conversation's.
            val replyToId = turns.lastOrNull()?.id ?: effectiveConversationId
            questionActionError = null
            startedNewTurnHere = true
            if (title == null) title = threadTitle(prompt)
            lastCelebratedTurnId = -1L
            wasStreaming = true
            haptics.play(HapticCue.MESSAGE_SENT)
            repository.startAsk(
                text = prompt,
                source = source,
                replyToTurnId = replyToId,
                forceNew = effectiveConversationId == null,
            )
        },
    )
    SideEffect { dock.thread = input }
    DisposableEffect(dock) { onDispose { dock.thread = null } }

    // The text moves with the input bar, when the keyboard opens or a request gets longer: the last item
    // on the screen stays as far above the bar as it was. The list only has the room to scroll after it
    // was laid out with the new padding, and at its end it corrects itself.
    LaunchedEffect(listState) {
        var padding = -1
        var held = -1
        var above = 0
        snapshotFlow { listState.layoutInfo }.collect { layout ->
            if (padding >= 0 && layout.afterContentPadding != padding) {
                val item = layout.visibleItemsInfo.firstOrNull { it.index == held }
                if (item != null) listState.dispatchRawDelta((item.offset - layout.barTop - above).toFloat())
            }
            val now = listState.layoutInfo
            padding = now.afterContentPadding
            now.visibleItemsInfo.lastOrNull { it.offset < now.barTop }?.let {
                held = it.index
                above = it.offset - now.barTop
            }
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        text = title ?: if (effectiveConversationId == null) "New conversation" else "Conversation",
                        style = MaterialTheme.typography.titleMedium,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                navigationIcon = {
                    IconButton(onClick = onNavigateBack) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                            contentDescription = "Back",
                        )
                    }
                },
                actions = {
                    ConnectionProblemBadge(connectionState = connectionState)
                    if (effectiveConversationId != null) {
                        IconButton(onClick = { loadConversation(effectiveConversationId!!) }) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = "Refresh thread",
                            )
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        when {
            isLoading && turns.isEmpty() -> {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(top = innerPadding.calculateTopPadding(), bottom = dock.height),
                    contentAlignment = Alignment.Center,
                ) {
                    LoadingIndicator()
                }
            }

            loadError != null && turns.isEmpty() -> {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(top = innerPadding.calculateTopPadding(), bottom = dock.height)
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        StatusBanner(text = loadError!!, isError = true)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (effectiveConversationId != null) {
                                FilledTonalButton(onClick = { loadConversation(effectiveConversationId!!) }) {
                                    Text("Retry")
                                }
                            }
                            if (enrollmentState.revoked) {
                                FilledTonalButton(onClick = onOpenSetup) {
                                    Text("Open Setup")
                                }
                            }
                        }
                    }
                }
            }

            turns.isEmpty() && !showLiveSnapshot -> {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(top = innerPadding.calculateTopPadding(), bottom = dock.height)
                        .padding(24.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = "Ask a question below to start a new thread.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            else -> {
                LazyColumn(
                    state = listState,
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(top = innerPadding.calculateTopPadding()),
                    contentPadding = remember(dock) { AboveDock(16.dp, 12.dp) { dock.height } },
                    verticalArrangement = Arrangement.spacedBy(24.dp),
                ) {
                    if (loaded.hasMore) {
                        item(key = "older") {
                            OlderTurns(hasFailed = olderFailed, onRetry = ::loadOlder)
                        }
                    }

                    items(
                        items = turns,
                        key = { "turn_${it.id}" },
                    ) { turn ->
                        TurnItem(
                            turn = turn,
                            onCopy = { copyTextToClipboard(context, it) },
                        )
                    }

                    if (showLiveSnapshot && matchingActiveTurn != null) {
                        item(key = "live_snapshot") {
                            ActiveTurnItem(
                                snapshot = matchingActiveTurn,
                                hidePromptBubble = turns.any { it.id == matchingActiveTurn.turnId },
                                isSubmittingQuestion = isSubmittingQuestion,
                                questionActionError = questionActionError,
                                onCopy = { copyTextToClipboard(context, it) },
                                onAnswerQuestion = { convId, answer ->
                                    isSubmittingQuestion = true
                                    questionActionError = null
                                    scope.launch {
                                        repository.answerQuestion(convId, answer)
                                            .onFailure { err ->
                                                questionActionError = err.message ?: "Failed to submit answer"
                                            }
                                        isSubmittingQuestion = false
                                    }
                                },
                                onOpenSetup = onOpenSetup,
                            )
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun OlderTurns(hasFailed: Boolean, onRetry: () -> Unit) {
    // The same height in both states, so that nothing moves.
    Box(modifier = Modifier.fillMaxWidth().height(48.dp), contentAlignment = Alignment.Center) {
        if (hasFailed) {
            TextButton(onClick = onRetry) { Text("Load older messages") }
        } else {
            LoadingIndicator()
        }
    }
}

@Composable
private fun TurnItem(
    turn: TurnRecord,
    onCopy: (String) -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (turn.request.isNotBlank()) {
            UserPromptBubble(text = turn.request)
        }

        if (turn.statusNotes.isNotEmpty()) {
            CollapsibleStatusNotes(notes = turn.statusNotes)
        }

        if (turn.answer.isNotBlank()) {
            AssistantMarkdown(
                markdown = turn.answer,
                streaming = false,
                modifier = Modifier.fillMaxWidth(),
                selectable = true,
            )
        } else if (turn.status == TurnStatus.RUNNING || turn.status == TurnStatus.QUEUED) {
            Text(
                text = "${turn.status.label}…",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        val errText = turn.errorMessage?.takeIf { it.isNotBlank() }
            ?: turn.failReason?.takeIf { it.isNotBlank() }?.let { "Failed: $it" }
        if (errText != null) {
            StatusBanner(text = errText, isError = true)
        }

        if (turn.answer.isNotBlank() || turn.widgets.isNotEmpty()) {
            AnswerFooter(answer = turn.answer, widgets = turn.widgets.size, onCopy = onCopy)
        }
    }
}

@Composable
private fun AnswerFooter(answer: String, widgets: Int, onCopy: (String) -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (answer.isNotBlank()) {
            // The icon, not its larger button, stands at the edge of the text.
            IconButton(onClick = { onCopy(answer) }, modifier = Modifier.offset(x = (-11).dp)) {
                Icon(
                    imageVector = Icons.Rounded.ContentCopy,
                    contentDescription = "Copy answer",
                    modifier = Modifier.size(18.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        if (widgets > 0) {
            MetaPill(
                text = if (widgets == 1) "1 widget, not shown here" else "$widgets widgets, not shown here",
                containerColor = MaterialTheme.colorScheme.secondaryContainer,
            )
        }
    }
}

@Composable
private fun ActiveTurnItem(
    snapshot: ActiveTurnSnapshot,
    hidePromptBubble: Boolean,
    isSubmittingQuestion: Boolean,
    questionActionError: String?,
    onCopy: (String) -> Unit,
    onAnswerQuestion: (Long, String) -> Unit,
    onOpenSetup: () -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (!hidePromptBubble && snapshot.promptText.isNotBlank()) {
            UserPromptBubble(text = snapshot.promptText)
        }

        if (snapshot.isStreaming) {
            val status = snapshot.progressStatus?.takeIf { it.isNotBlank() }
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                ThinkingWave(step = status)
                Text(
                    text = status ?: "Thinking…",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        } else if (!snapshot.isCompleted) {
            Text(
                text = "Turn stopped",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }

        if (snapshot.statusNotes.isNotEmpty()) {
            CollapsibleStatusNotes(notes = snapshot.statusNotes)
        }

        if (snapshot.streamedMarkdown.isNotBlank()) {
            AssistantMarkdown(
                markdown = snapshot.streamedMarkdown,
                streaming = snapshot.isStreaming,
                modifier = Modifier.fillMaxWidth(),
                selectable = true,
            )
        }

        val pending = snapshot.pendingQuestion
        val convId = snapshot.conversationId
        if (pending != null && convId != null) {
            PendingQuestionCard(
                question = pending,
                isSubmitting = isSubmittingQuestion,
                errorMessage = questionActionError,
                onAnswer = { answer -> onAnswerQuestion(convId, answer) },
            )
        }

        if (snapshot.errorMessage != null || snapshot.isRevoked) {
            StatusBanner(
                text = snapshot.errorMessage ?: "Device certificate was revoked.",
                isError = true,
            )
            if (snapshot.isRevoked) {
                FilledTonalButton(onClick = onOpenSetup) {
                    Text("Open Setup")
                }
            }
        }

        if (!snapshot.isStreaming && snapshot.streamedMarkdown.isNotBlank()) {
            AnswerFooter(answer = snapshot.streamedMarkdown, widgets = 0, onCopy = onCopy)
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PendingQuestionCard(
    question: PendingQuestion,
    isSubmitting: Boolean,
    errorMessage: String?,
    onAnswer: (String) -> Unit,
) {
    var openAnswer by remember(question.askedAtMs) { mutableStateOf("") }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.Large,
        color = MaterialTheme.colorScheme.tertiaryContainer,
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = "Question",
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onTertiaryContainer,
            )
            Text(
                text = question.question,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onTertiaryContainer,
            )

            if (errorMessage != null) {
                StatusBanner(text = errorMessage, isError = true)
            }

            when (question.kind) {
                QuestionKind.YES_NO -> {
                    ButtonGroup(
                        overflowIndicator = { menuState ->
                            ButtonGroupDefaults.OverflowIndicator(menuState = menuState)
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        clickableItem(
                            onClick = { onAnswer("yes") },
                            label = "Yes",
                            weight = 1f,
                            enabled = !isSubmitting,
                        )
                        clickableItem(
                            onClick = { onAnswer("no") },
                            label = "No",
                            weight = 1f,
                            enabled = !isSubmitting,
                        )
                    }
                }

                QuestionKind.OPEN -> {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        TextField(
                            value = openAnswer,
                            onValueChange = { openAnswer = it },
                            placeholder = { Text("Type your answer…") },
                            shape = ShapeDefaults.ExtraLarge,
                            colors = TextFieldDefaults.colors(
                                focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                focusedIndicatorColor = Color.Transparent,
                                unfocusedIndicatorColor = Color.Transparent,
                                disabledIndicatorColor = Color.Transparent,
                            ),
                            singleLine = false,
                            maxLines = 4,
                            modifier = Modifier.weight(1f),
                        )
                        FilledIconButton(
                            onClick = {
                                val trimmed = openAnswer.trim()
                                if (trimmed.isNotEmpty()) {
                                    onAnswer(trimmed)
                                }
                            },
                            enabled = !isSubmitting && openAnswer.isNotBlank(),
                        ) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.Send,
                                contentDescription = "Send answer",
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun UserPromptBubble(text: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Surface(
            modifier = Modifier.widthIn(max = 320.dp),
            shape = ShapeDefaults.Large,
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
        ) {
            SelectionContainer {
                Text(
                    text = text,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                )
            }
        }
    }
}

@Composable
private fun CollapsibleStatusNotes(notes: List<StatusNote>) {
    var expanded by remember { mutableStateOf(false) }

    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Surface(
            onClick = { expanded = !expanded },
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    text = "${notes.size} step${if (notes.size == 1) "" else "s"}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Icon(
                    imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                    contentDescription = if (expanded) "Hide steps" else "Show steps",
                    modifier = Modifier.size(16.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        AnimatedVisibility(visible = expanded) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 6.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                notes.forEach { note ->
                    Text(
                        text = buildString {
                            append(note.text)
                            if (!note.answer.isNullOrBlank()) {
                                append(" → ")
                                append(note.answer)
                            }
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun MetaPill(
    text: String,
    containerColor: Color = MaterialTheme.colorScheme.surfaceContainerHighest,
) {
    Surface(
        shape = CircleShape,
        color = containerColor,
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
        )
    }
}

private val LazyListLayoutInfo.barTop: Int get() = viewportEndOffset - afterContentPadding

private fun copyTextToClipboard(context: Context, text: String) {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    // Android itself shows what was copied.
    clipboard.setPrimaryClip(ClipData.newPlainText("Hey Computer", text))
}

internal fun threadTitle(request: String): String? =
    request.lineSequence().map(String::trim).firstOrNull(String::isNotEmpty)

/** Older turns are loaded when this few are left above. */
private const val LOAD_OLDER_WITHIN = 5

/** Stands for a turn that has no id yet. */
private const val PENDING_TURN = -1L
