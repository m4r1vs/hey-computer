package io.github.m4r1vs.heycomputer.ui.main

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CloudOff
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.github.m4r1vs.heycomputer.data.ActiveTurnSnapshot
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.data.answerNow
import io.github.m4r1vs.heycomputer.markdown.MarkdownDocuments
import io.github.m4r1vs.heycomputer.markdown.MarkdownNative
import io.github.m4r1vs.heycomputer.markdown.hasNoText
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.card.AnswerContent
import io.github.m4r1vs.heycomputer.ui.card.CardHost
import io.github.m4r1vs.heycomputer.ui.card.LocalScrollBy
import io.github.m4r1vs.heycomputer.ui.card.rememberPhotos
import io.github.m4r1vs.heycomputer.ui.components.LateLoadingIndicator
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.TurnQuestion
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.components.withAnswers
import io.github.m4r1vs.heycomputer.ui.composer.ComposerAction
import io.github.m4r1vs.heycomputer.ui.composer.ComposerCancel
import io.github.m4r1vs.heycomputer.ui.composer.ComposerOffer
import io.github.m4r1vs.heycomputer.ui.composer.hasAnswer
import io.github.m4r1vs.heycomputer.ui.composer.turnState
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.ui.theme.conversationTitle
import io.github.m4r1vs.heycomputer.ui.theme.question
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardMessage
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.replacedCards
import io.github.m4r1vs.heycomputer.wire.FailReason
import io.github.m4r1vs.heycomputer.wire.InputSource
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import io.github.m4r1vs.heycomputer.wire.TurnRecord
import io.github.m4r1vs.heycomputer.wire.TurnStatus
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

@OptIn(
    ExperimentalFoundationApi::class,
    ExperimentalMaterial3Api::class,
    ExperimentalMaterial3ExpressiveApi::class,
)
@Composable
internal fun ThreadDetailScreen(
    conversationId: Long,
    initialTitle: String?,
    /** A person has it in front of them. */
    isVisible: Boolean,
    repository: HeyComputerBackend,
    cache: ThreadCache,
    dock: ComposerDock,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    onNavigateBack: () -> Unit,
    onOpenSetup: () -> Unit,
    haptics: HapticsPlayer = NoOpHapticsPlayer,
    cardInputs: CardInputs = remember { CardInputs() },
    cardActions: CardActions? = null,
    cardPhotos: CardPhotos? = null,
    composer: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val activeTurn by repository.activeTurn.collectAsStateWithLifecycle()

    var startedNewTurnHere by rememberSaveable(conversationId) { mutableStateOf(false) }
    var title by rememberSaveable(conversationId) { mutableStateOf(initialTitle) }
    var attachedHere by remember(conversationId) { mutableStateOf(false) }
    var unfinishedTurnId by remember(conversationId) { mutableStateOf<Long?>(null) }

    var loaded by remember(conversationId) { mutableStateOf(cache[conversationId]) }
    val turns = loaded.shown
    LaunchedEffect(loaded) { cache[conversationId] = loaded }
    // So that a recreated activity finds the turn it was scrolled to.
    var loadedCount by rememberSaveable(conversationId) { mutableStateOf(0) }
    LaunchedEffect(loaded.turns.size) { if (loaded.turns.isNotEmpty()) loadedCount = loaded.turns.size }
    var isLoadingOlder by remember(conversationId) { mutableStateOf(false) }
    var olderFailed by remember(conversationId) { mutableStateOf(false) }
    var isLoading by remember(conversationId) { mutableStateOf(true) }
    var loadError by remember(conversationId) { mutableStateOf<String?>(null) }

    var questionActionError by remember { mutableStateOf<String?>(null) }
    var isSubmittingQuestion by remember { mutableStateOf(false) }
    // Written in the input bar, for the card of the question.
    var writtenAnswer by remember { mutableStateOf<String?>(null) }
    var isCancelling by remember { mutableStateOf(false) }

    var wasStreaming by remember(conversationId) { mutableStateOf(false) }
    var lastCelebratedTurnId by remember(conversationId) { mutableStateOf(-1L) }
    var lastQuestionKey by remember(conversationId) { mutableStateOf<Pair<Long?, Long>?>(null) }

    // The assistant overlay shows a running active turn instead of listening, so a turn that was only
    // watched here must not stay the active one.
    DisposableEffect(conversationId) {
        onDispose {
            val watched = repository.activeTurn.value
            if (attachedHere && watched?.conversationId == conversationId) {
                repository.clearActiveTurn()
            }
        }
    }

    /** Gets all that is over, and who asked first if no title came along. */
    suspend fun load() {
        isLoading = true
        loadError = null
        val limit = if (loaded.turns.isEmpty()) loadedCount.toLong() else 0L
        repository.fetchConversation(conversationId, limit = limit.coerceAtLeast(LoadedTurns.PAGE_SIZE))
            .onSuccess { fetched ->
                loaded = loaded.withNewest(fetched)
                // Opened from a notification. The id is that of the thread's first turn.
                if (title == null) {
                    val first = fetched.turns.firstOrNull { it.id == conversationId }
                        ?: repository.fetchTurn(conversationId).getOrNull()
                    title = first?.request?.let(::threadTitle)
                }
            }
            .onFailure { err ->
                loadError = err.message ?: NOT_LOADED
            }
        isLoading = false
    }

    /** Takes up what was asked on another device, or has waited and begins now. */
    suspend fun followUnfinishedTurn() {
        val feed = repository.fetchHistoryFeed(limit = 1).getOrNull() ?: return
        val newest = feed.items.firstOrNull { it.conversationId == conversationId }?.id
        // It began and ended since the last look.
        if (newest != null && loaded.shown.none { it.id >= newest }) load()
        // The server refuses to attach to a turn that has not started.
        val unfinished = feed.activeThreads
            .firstOrNull { it.conversationId == conversationId && it.status != TurnStatus.QUEUED }
        unfinishedTurnId = unfinished?.id
        if (unfinished == null) return

        val shown = repository.activeTurn.value
        // It is followed already, or it was stopped and ends at the daemon a little later.
        if (shown?.turnId == unfinished.id && (shown.isStreaming || shown.failReason == FailReason.CANCELLED)) return
        attachedHere = true
        startedNewTurnHere = false
        repository.attachToConversation(conversationId)
    }

    fun loadOlder() {
        val first = loaded.turns.firstOrNull()?.id ?: return
        if (isLoadingOlder) return
        isLoadingOlder = true
        olderFailed = false
        scope.launch {
            repository.fetchConversation(conversationId, before = first)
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

    LaunchedEffect(repository, conversationId) {
        repository.changedCards.collect { loaded = loaded.withCards(it) }
    }

    // The thread opens at its end, and is read upwards from there.
    LaunchedEffect(turns) { MarkdownDocuments.preload(turns.map { it.answer }.asReversed()) }

    val matchingActiveTurn: ActiveTurnSnapshot? = activeTurn?.takeIf { snapshot ->
        snapshot.conversationId == conversationId ||
            (snapshot.turnId != null && snapshot.turnId == unfinishedTurnId) ||
            (startedNewTurnHere && snapshot.conversationId == null)
    }

    val isLive = matchingActiveTurn?.isStreaming == true
    // One that was just taken in by the running turn, or has begun, is in the conversation.
    val waiting = matchingActiveTurn?.waiting.orEmpty()
        .filter { message -> message.turnId != null && turns.none { it.id == message.turnId } }

    // The stream tells all of a turn that runs, but nothing tells that one starts on another device.
    LaunchedEffect(isVisible, isLive, waiting.size) {
        if (!isVisible) return@LaunchedEffect
        if (matchingActiveTurn?.failReason != null) loaded = loaded.withInterrupted(matchingActiveTurn)
        load()
        while (!isLive) {
            followUnfinishedTurn()
            delay(FOLLOW_MS)
        }
    }

    val newestOver = turns.lastOrNull()?.id
    LaunchedEffect(isVisible, newestOver) {
        if (isVisible && newestOver != null) repository.markSeen(conversationId, newestOver)
    }

    // The turn ended between the feed and the attach: its answer is in the conversation by now, and the
    // refusal is no error to show.
    val attachRefused = attachedHere && matchingActiveTurn != null && !matchingActiveTurn.isStreaming &&
        matchingActiveTurn.turnId == null && !matchingActiveTurn.isRevoked
    LaunchedEffect(attachRefused) {
        if (attachRefused) {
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
                questionActionError = null
                writtenAnswer = null
                haptics.play(HapticCue.QUESTION_ASKED)
            }
        }
    }

    // Once it is over, it gives way to its record.
    val showLiveSnapshot = matchingActiveTurn != null && !attachRefused &&
        (isLive || turns.none { it.id == matchingActiveTurn.turnId })

    // Only for a new last turn: scrolling on every chunk would take a reader back to the start of the
    // answer. A thread opens at its last turn, and is not scrolled again when the activity is recreated.
    val placed = placedTurns(turns, matchingActiveTurn?.takeIf { showLiveSnapshot })
    val lastItem = when {
        showLiveSnapshot -> matchingActiveTurn.turnId ?: PENDING_TURN
        // The answer, and not what it has taken in below it.
        else -> (turns.lastOrNull { !it.isTakenIn } ?: turns.lastOrNull())?.id
    }
    var scrolledTo by rememberSaveable(conversationId) { mutableStateOf<Long?>(null) }
    LaunchedEffect(lastItem) {
        if (lastItem == null || lastItem == scrolledTo) return@LaunchedEffect
        val own = if (showLiveSnapshot) placed.above.size else turns.indexOfLast { it.id == lastItem }
        val index = own + (if (loaded.hasMore) 1 else 0)
        if (scrolledTo == null) listState.scrollToItem(index) else listState.animateScrollToItem(index)
        scrolledTo = lastItem
    }

    LaunchedEffect(waiting.lastOrNull()?.turnId) {
        if (waiting.isNotEmpty() && scrolledTo != null) {
            // Not before the list has the new one.
            withFrameNanos { }
            listState.animateScrollToItem(listState.layoutInfo.totalItemsCount)
        }
    }

    // Not before the thread is at its end: a new list starts at its top.
    val canLoadOlder = loaded.hasMore && scrolledTo != null
    LaunchedEffect(canLoadOlder) {
        if (!canLoadOlder) return@LaunchedEffect
        snapshotFlow {
            listState.firstVisibleItemIndex < LOAD_OLDER_WITHIN && !isLoadingOlder && !olderFailed
        }.collect { isDue -> if (isDue) loadOlder() }
    }

    val liveCards = matchingActiveTurn?.takeIf { showLiveSnapshot }?.widgets
    val liveTurnId = matchingActiveTurn?.turnId
    val isAsked = matchingActiveTurn?.openQuestion != null
    val changes = remember(cardInputs, turns, liveCards, liveTurnId, isAsked) {
        val live = if (liveCards != null && liveTurnId != null) liveTurnId to liveCards else null
        threadChanges(cardInputs, turns, live, isAsked)
    }

    val cancellable = matchingActiveTurn?.takeIf { isLive }
    val message = threadMessage(
        live = matchingActiveTurn,
        isCancelling = isCancelling,
        isConnected = connectionState is WsConnectionState.Connected,
        isCardStarting = cardActions?.isStarting == true,
        lastTurnId = turns.lastOrNull()?.id ?: conversationId,
    )
    fun answerQuestion(answer: String) {
        isSubmittingQuestion = true
        questionActionError = null
        scope.launch {
            repository.answerNow(conversationId, answer).onFailure { err ->
                val problem = err.message ?: SharedCopy.shared.composer.answerNotSent
                // What was written goes back to where it was written, and the reason with it.
                if (writtenAnswer == answer) dock.giveBack(answer, problem) else questionActionError = problem
            }
            writtenAnswer = null
            isSubmittingQuestion = false
        }
    }

    fun start(text: String, source: InputSource, replyTo: Long, isNudge: Boolean, onSettled: (Boolean) -> Unit) {
        repository.startAsk(text, source, replyTo, isNudge = isNudge, onSettled = onSettled)
        startedNewTurnHere = true
        attachedHere = false
        if (title == null) title = threadTitle(text)
        lastCelebratedTurnId = -1L
        wasStreaming = true
        haptics.play(HapticCue.MESSAGE_SENT)
    }

    fun queue(message: CardMessage, source: InputSource, replyTo: Long) {
        haptics.play(HapticCue.MESSAGE_SENT)
        scope.launch {
            repository.queueFollowUp(message.text, source, replyTo)
                .onFailure { dock.giveBack(message.text, SharedCopy.shared.composer.notQueued) }
                .let { message.settle(it.isSuccess) }
        }
    }

    val latestMessage by rememberUpdatedState(message)
    val latestLive by rememberUpdatedState(matchingActiveTurn)

    /** False if it has begun, or is part of the turn that runs. */
    suspend fun takeBack(turnId: Long, problem: String): Boolean = repository.removeQueued(turnId).getOrElse {
        dock.problem = problem
        false
    }

    fun nudgeNow(turnId: Long, text: String) {
        // It must not be lost between the two if this screen is left.
        scope.launch(NonCancellable) {
            val problem = SharedCopy.shared.composer.notNudged
            if (!takeBack(turnId, problem)) return@launch
            val onSettled = { isAccepted: Boolean -> if (!isAccepted) dock.giveBack(text, problem) }
            when (val to = latestMessage) {
                is ThreadMessage.Queue -> {
                    latestLive?.let { loaded = loaded.withInterrupted(it) }
                    start(text, InputSource.TYPED, to.turnId, isNudge = true, onSettled)
                }
                is ThreadMessage.Ask -> start(text, InputSource.TYPED, to.replyTo, isNudge = false, onSettled)
                // A question came meanwhile, and this is no answer to it.
                ThreadMessage.Answer, is ThreadMessage.NotYet -> dock.giveBack(text, problem)
            }
        }
    }

    val words = SharedCopy.shared
    val snapshot = matchingActiveTurn?.takeUnless { attachRefused }
    val input = ThreadInput(
        turn = snapshot?.run {
            turnState(isRunning = isStreaming, isAsked = openQuestion != null, hasAnswer = isCompleted || hasAnswer(streamedMarkdown, widgets))
        },
        step = snapshot?.progressStatus,
        placeholder = when {
            matchingActiveTurn?.openQuestion != null -> words.turn.answerHint
            cancellable != null -> words.ask.queuePlaceholder
            else -> words.ask.placeholder
        },
        canSend = message !is ThreadMessage.NotYet && !isSubmittingQuestion,
        sendAs = when {
            matchingActiveTurn?.openQuestion != null -> ComposerAction.ANSWER
            cancellable != null -> ComposerAction.QUEUE
            else -> ComposerAction.SEND
        },
        hint = (message as? ThreadMessage.NotYet)?.reason,
        changes = changes,
        cancel = cancellable?.let { running ->
            ComposerCancel(
                isReady = running.turnId != null && !isCancelling,
            ) {
                val turnId = running.turnId ?: return@ComposerCancel
                isCancelling = true
                scope.launch {
                    repository.cancelTurn(turnId).onFailure { dock.problem = words.composer.notStopped }
                    isCancelling = false
                }
            }
        },
        onSend = send@{ source, text ->
            when (message) {
                is ThreadMessage.NotYet -> return@send false

                ThreadMessage.Answer -> text().text.let { answer ->
                    writtenAnswer = answer
                    answerQuestion(answer)
                }

                is ThreadMessage.Queue -> queue(text(), source, message.turnId)

                is ThreadMessage.Ask -> text().let {
                    start(it.text, source, message.replyTo, isNudge = false, onSettled = it::settle)
                }
            }
            true
        },
    )
    SideEffect { dock.thread = input }
    val latestInput by rememberUpdatedState(input)
    val replaced = remember(turns, matchingActiveTurn?.turnId, matchingActiveTurn?.widgets) {
        val live = matchingActiveTurn?.let { (it.turnId ?: return@let null) to it.widgets }
        replacedCards(turns.map { it.id to it.widgets } + listOfNotNull(live))
    }
    // What a card sends goes the way of what is typed, but never as a nudge.
    val cannotSend = matchingActiveTurn?.isStreaming == true || message !is ThreadMessage.Ask
    val startedBy = activeTurn?.takeIf { it.isStreaming }?.startedBy
    val photos = rememberPhotos(cardPhotos, conversationId)
    val cards = remember(cardInputs, cardActions, photos, conversationId, cannotSend, startedBy, replaced, dock) {
        CardHost(
            inputs = cardInputs,
            isAnswering = cannotSend,
            conversationId = conversationId,
            actions = cardActions,
            photos = photos,
            startedBy = startedBy,
            replaced = replaced,
            onPrompt = { latestInput.onSend(InputSource.TYPED) { CardMessage(it) } },
            onCompose = { text, hint -> dock.offer = ComposerOffer(text, hint) },
            onStart = {
                // As for a message that is sent here.
                startedNewTurnHere = true
                lastCelebratedTurnId = -1L
                wasStreaming = true
                haptics.play(HapticCue.MESSAGE_SENT)
            },
        )
    }
    // The nudge did not get through, and the turn is seen to go on.
    LaunchedEffect(isLive, liveTurnId) { if (isLive && liveTurnId != null) loaded = loaded.withoutInterrupted(liveTurnId) }
    DisposableEffect(dock) { onDispose { dock.thread = null } }

    // The text moves with the input bar, when the keyboard opens or a request gets longer, and makes room
    // for the banner: the last item on the screen stays as far above the bar as it was. The list only has the room to scroll after it
    // was laid out with the new padding, and at its end it corrects itself. The changes on a card are left out, or
    // the next row to tick would move away under the finger.
    val density = LocalDensity.current
    val aboveDock = remember(dock) { AboveDock(16.dp, 12.dp, dock) }
    LaunchedEffect(listState, aboveDock, density) {
        fun barTop(layout: LazyListLayoutInfo) = layout.viewportEndOffset - layout.afterContentPadding +
            with(density) { aboveDock.changesHeight.roundToPx() }
        var lastTop = -1
        var held = -1
        var above = 0
        snapshotFlow { listState.layoutInfo }.collect { layout ->
            val top = barTop(layout)
            if (lastTop >= 0 && top != lastTop) {
                val item = layout.visibleItemsInfo.firstOrNull { it.index == held }
                if (item != null) listState.dispatchRawDelta((item.offset - top - above).toFloat())
            }
            val now = listState.layoutInfo
            lastTop = barTop(now)
            now.visibleItemsInfo.lastOrNull { it.offset < lastTop }?.let {
                held = it.index
                above = it.offset - lastTop
            }
        }
    }

    val titleStyle = MaterialTheme.typography.conversationTitle
    // Two lines have to fit, also in large type.
    val titleHeight = with(LocalDensity.current) { titleStyle.lineHeight.toDp() * 2 + 8.dp }
        .coerceAtLeast(TopAppBarDefaults.TopAppBarExpandedHeight)
    Scaffold(
        topBar = {
            Column {
                TopAppBar(
                    title = {
                        Text(
                            text = title.orEmpty(),
                            style = titleStyle,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    expandedHeight = titleHeight,
                    navigationIcon = {
                        IconButton(onClick = onNavigateBack) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                                contentDescription = SharedCopy.shared.action.back,
                            )
                        }
                    },
                    actions = {
                        ConnectionProblemBadge(connectionState = connectionState)
                        IconButton(onClick = { scope.launch { load() } }) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = SharedCopy.shared.action.refresh,
                            )
                        }
                    },
                )
                // The text on the screen may then be what the thread was before.
                AnimatedVisibility(visible = loadError != null && turns.isNotEmpty()) {
                    StatusBanner(
                        text = "Not up to date: ${loadError.orEmpty()}",
                        isError = true,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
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
                    LateLoadingIndicator()
                }
            }

            loadError != null && turns.isEmpty() -> {
                NotLoaded(
                    reason = loadError!!,
                    onRetry = { scope.launch { load() } },
                    onOpenSetup = onOpenSetup.takeIf { enrollmentState.revoked },
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(top = innerPadding.calculateTopPadding(), bottom = dock.height),
                )
            }

            else -> {
                val seen = remember(dock, density) { SeenAboveDock { with(density) { dock.height.toPx() } } }
                CompositionLocalProvider(
                    LocalBringIntoViewSpec provides seen,
                    LocalScrollBy provides { listState.dispatchRawDelta(it) },
                ) {
                    LazyColumn(
                        state = listState,
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(top = innerPadding.calculateTopPadding()),
                        contentPadding = aboveDock,
                        verticalArrangement = Arrangement.spacedBy(24.dp),
                    ) {
                        if (loaded.hasMore) {
                            item(key = "older") {
                                OlderTurns(hasFailed = olderFailed, onRetry = ::loadOlder)
                            }
                        }

                        fun turnItems(turns: List<TurnRecord>) = items(turns, key = { "turn_${it.id}" }) { turn ->
                            TurnItem(
                                turn = turn,
                                cards = cards,
                                onCopy = { copyTextToClipboard(context, it) },
                            )
                        }
                        turnItems(placed.above)

                        if (showLiveSnapshot && matchingActiveTurn != null) {
                            item(key = "live_snapshot") {
                                ActiveTurnItem(
                                    snapshot = matchingActiveTurn,
                                    cards = cards,
                                    isSubmittingQuestion = isSubmittingQuestion,
                                    questionActionError = questionActionError,
                                    onCopy = { copyTextToClipboard(context, it) },
                                    writtenAnswer = writtenAnswer,
                                    onAnswerQuestion = ::answerQuestion,
                                    onStop = { input.cancel?.onCancel?.invoke() },
                                    onOpenSetup = onOpenSetup,
                                    haptics = haptics,
                                    dockHeight = { dock.height },
                                )
                            }
                        }

                        turnItems(placed.below)

                        items(waiting, key = { "waiting_${it.turnId}" }) { message ->
                            val turnId = message.turnId ?: return@items
                            WaitingMessageItem(
                                text = message.text,
                                // The daemon would take it as the answer to an open question.
                                onNudge = { nudgeNow(turnId, message.text) }.takeIf { isLive && !isAsked },
                                onRemove = {
                                    scope.launch { takeBack(turnId, SharedCopy.shared.composer.notRemoved) }
                                },
                                enabled = connectionState is WsConnectionState.Connected,
                                // Not faded out: what is nudged moves into the turn above it, and a list that
                                // scrolls meanwhile leaves the faded one standing over that.
                                modifier = Modifier.animateItem(fadeOutSpec = null),
                            )
                        }
                    }
                }
            }
        }
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) { composer() }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun NotLoaded(
    reason: String,
    onRetry: () -> Unit,
    onOpenSetup: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Box(modifier, contentAlignment = Alignment.Center) {
        Column(
            modifier = Modifier.verticalScroll(rememberScrollState()).padding(24.dp).widthIn(max = 360.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Surface(Modifier.size(96.dp), MaterialShapes.SoftBurst.toShape(), colors.errorContainer) {
                Icon(
                    imageVector = Icons.Rounded.CloudOff,
                    contentDescription = null,
                    modifier = Modifier.padding(30.dp),
                    tint = colors.onErrorContainer,
                )
            }
            Text(
                text = NOT_LOADED,
                // The headline of this screen is the title of the conversation.
                style = MaterialTheme.typography.titleMedium,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 20.dp).semantics { heading() },
            )
            Text(
                text = reason,
                style = MaterialTheme.typography.bodyLarge,
                color = colors.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 8.dp, bottom = 24.dp),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = onRetry, shapes = ButtonDefaults.shapes()) { Text("Retry") }
                if (onOpenSetup != null) {
                    FilledTonalButton(onClick = onOpenSetup, shapes = ButtonDefaults.shapes()) { Text("Open Setup") }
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

/** What the server stores as the answer of a message that the running turn took in, which has the real one. */
private val TAKEN_IN = Regex("""\((addressed in|answered runtime question on active) turn #\d+\)""")

private val TurnRecord.isTakenIn get() = TAKEN_IN.matches(answer)

internal class PlacedTurns(val above: List<TurnRecord>, val below: List<TurnRecord>)

/** Where [turns] stand around the [live] one: below it is what it has taken in, which the store may not tell yet. */
internal fun placedTurns(turns: List<TurnRecord>, live: ActiveTurnSnapshot?): PlacedTurns {
    val id = live?.turnId ?: return PlacedTurns(turns, emptyList())
    val (above, below) = turns.partition { it.id <= id }
    val untold = live.takenIn.filter { message -> turns.none { it.id == message.turnId } }.mapNotNull { message ->
        TurnRecord(
            id = message.turnId ?: return@mapNotNull null,
            lane = Lane.THREAD,
            status = TurnStatus.COMPLETED,
            conversationId = live.conversationId ?: id,
            createdAtMs = message.atMs,
            request = message.text,
            answer = "",
        )
    }
    return PlacedTurns(above, (below + untold).sortedBy { it.id })
}

@Composable
private fun TurnItem(
    turn: TurnRecord,
    cards: CardHost,
    onCopy: (String) -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        // What a card asks for is worded for Computer, with all that the card knows.
        if (turn.request.isNotBlank() && turn.startedByAction == null) {
            UserPromptBubble(text = turn.request)
        }

        // Not of one that a nudge cut short: what comes next says so.
        val problem = turn.errorMessage?.takeIf { it.isNotBlank() }
        if (turn.status == TurnStatus.FAILED || turn.status == TurnStatus.CANCELLED && turn.failReason != null) {
            HowItEnded(isStopped = turn.status == TurnStatus.CANCELLED)
        }

        Steps(notes = turn.statusNotes)

        val answer = if (turn.isTakenIn) "" else turn.answer
        if (answer.isNotBlank() || turn.widgets.isNotEmpty()) {
            AnswerContent(
                turnId = turn.id,
                markdown = answer,
                widgets = turn.widgets,
                streaming = false,
                host = cards,
                modifier = Modifier.fillMaxWidth(),
                selectable = true,
            )
        }

        if (problem != null && turn.status != TurnStatus.CANCELLED) StatusBanner(text = problem, isError = true)

        if (!hasNoText(answer)) AnswerFooter(answer = answer, onCopy = onCopy)
    }
}

@Composable
private fun HowItEnded(isStopped: Boolean, modifier: Modifier = Modifier) {
    Text(
        text = with(SharedCopy.shared.turn) { if (isStopped) cancelled else failed },
        style = MaterialTheme.typography.titleMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

/** What the turn did and asked. */
@Composable
private fun Steps(
    notes: List<StatusNote>,
    isRunning: Boolean = false,
    current: String? = null,
    answeredHere: List<StatusNote> = emptyList(),
) {
    TurnSteps(withAnswers(notes, answeredHere), isRunning = isRunning, current = current)
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun AnswerFooter(answer: String, onCopy: (String) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val motion = MaterialTheme.motionScheme
    var copies by remember { mutableIntStateOf(0) }
    var isCopied by remember { mutableStateOf(false) }
    LaunchedEffect(copies) {
        isCopied = copies > 0
        delay(COPIED_MS)
        isCopied = false
    }
    // The icon, not its larger button, stands at the edge of the text.
    IconButton(
        onClick = {
            onCopy(MarkdownNative.sourceWithoutSlots(answer) ?: answer)
            copies++
        },
        shapes = IconButtonDefaults.shapes(),
        modifier = Modifier.offset(x = (-11).dp),
    ) {
        AnimatedContent(
            targetState = isCopied,
            transitionSpec = {
                (scaleIn(motion.fastSpatialSpec(), 0.4f) + fadeIn(motion.fastEffectsSpec()))
                    .togetherWith(scaleOut(motion.fastSpatialSpec(), 0.4f) + fadeOut(motion.fastEffectsSpec()))
            },
            label = "copied",
        ) { isDone ->
            Icon(
                imageVector = if (isDone) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                contentDescription = SharedCopy.shared.turn.copyAnswer,
                modifier = Modifier.size(20.dp),
                tint = if (isDone) colors.primary else colors.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun ActiveTurnItem(
    snapshot: ActiveTurnSnapshot,
    cards: CardHost,
    isSubmittingQuestion: Boolean,
    questionActionError: String?,
    writtenAnswer: String?,
    onCopy: (String) -> Unit,
    onAnswerQuestion: (String) -> Unit,
    onStop: () -> Unit,
    onOpenSetup: () -> Unit,
    haptics: HapticsPlayer,
    dockHeight: () -> Dp,
) {
    val motion = MaterialTheme.motionScheme
    val question = snapshot.openQuestion
    // All of the question is in view with what it can be answered with: also when the keyboard opens, and when the
    // card grows around the answer that was written for it.
    val card = remember { BringIntoViewRequester() }
    var cardHeight by remember { mutableIntStateOf(0) }
    val isAsked by rememberUpdatedState(question != null)
    LaunchedEffect(card) {
        snapshotFlow { Triple(isAsked, cardHeight, dockHeight()) }.collectLatest { (isAsked) ->
            if (isAsked) card.bringIntoView()
        }
    }
    val answeredHere = remember(snapshot.turnId) { mutableStateListOf<StatusNote>() }

    Column(modifier = Modifier.fillMaxWidth()) {
        if (snapshot.promptText.isNotBlank() && snapshot.startedBy == null) {
            UserPromptBubble(text = snapshot.promptText)
            Spacer(Modifier.height(12.dp))
        }

        // Without a reason only the view of it ended, which the banner says.
        if (!snapshot.isStreaming && snapshot.failReason != null) {
            HowItEnded(
                isStopped = snapshot.failReason == FailReason.CANCELLED,
                modifier = Modifier.padding(bottom = 12.dp),
            )
        }

        // The view of a turn can end while its question is still open, and it can be answered then too.
        TurnQuestion(
            question = question,
            isSubmitting = isSubmittingQuestion,
            error = questionActionError,
            cleared = snapshot.clearedQuestion,
            haptics = haptics,
            onAnswer = onAnswerQuestion,
            onStop = onStop,
            writtenAnswer = writtenAnswer,
            onAnswered = { asked, answer -> answeredHere += StatusNote(0L, StatusNoteKind.QUESTION, asked, answer) },
            modifier = Modifier.bringIntoViewRequester(card).onSizeChanged { cardHeight = it.height },
            below = 8.dp,
        )

        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            // All that it does then is to wait, which the card says.
            if (question == null) {
                Steps(
                    notes = snapshot.statusNotes,
                    isRunning = snapshot.isStreaming,
                    current = snapshot.progressStatus,
                    answeredHere = answeredHere,
                )
            }

            if (!hasNoText(snapshot.streamedMarkdown, isGrowing = snapshot.isStreaming) || snapshot.widgets.isNotEmpty()) {
                AnswerContent(
                    turnId = snapshot.turnId,
                    markdown = snapshot.streamedMarkdown,
                    widgets = snapshot.widgets,
                    streaming = snapshot.isStreaming,
                    host = cards,
                    modifier = Modifier.fillMaxWidth(),
                    selectable = true,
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

            if (!snapshot.isStreaming && !hasNoText(snapshot.streamedMarkdown)) {
                AnswerFooter(answer = snapshot.streamedMarkdown, onCopy = onCopy)
            }
        }
    }
}

/** The question that can be answered here. A turn that was cancelled or failed keeps its last one. */
internal val ActiveTurnSnapshot.openQuestion: PendingQuestion?
    get() = pendingQuestion.takeIf { conversationId != null && failReason == null && !isRevoked }

@Composable
private fun UserPromptBubble(text: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Surface(
            modifier = Modifier.widthIn(max = 320.dp),
            shape = PROMPT_SHAPE,
            color = MaterialTheme.colorScheme.surfaceContainerHighest,
        ) {
            SelectionContainer {
                Text(
                    text = text,
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                )
            }
        }
    }
}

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

/** Its tail points to the one who said it. */
internal val PROMPT_SHAPE = RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp, bottomEnd = 6.dp, bottomStart = 22.dp)

private const val COPIED_MS = 1500L

private const val FOLLOW_MS = 2_500L

private const val NOT_LOADED = "This conversation did not load"
