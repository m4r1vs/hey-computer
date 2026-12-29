package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.watchedBy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.composer.ComposerCancel
import io.github.m4r1vs.heycomputer.ui.composer.ComposerListening
import io.github.m4r1vs.heycomputer.ui.composer.ComposerNotice
import io.github.m4r1vs.heycomputer.ui.composer.ComposerOffer
import io.github.m4r1vs.heycomputer.ui.composer.composerChanges
import io.github.m4r1vs.heycomputer.ui.composer.rememberDictation
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.CardMessage
import io.github.m4r1vs.heycomputer.widget.withOffer
import io.github.m4r1vs.heycomputer.wire.InputSource
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * The list with a thread or [setup] over it, and the one input bar that the list and the threads
 * share: it stays where it is while a thread slides in or is swiped away.
 */
@Composable
internal fun MainScreens(
    route: MainRoute,
    onRoute: (MainRoute) -> Unit,
    repository: HeyComputerBackend,
    speechController: SpeechController,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    isResumed: Boolean,
    hasMicPermission: Boolean,
    onRequestMicPermission: () -> Unit,
    haptics: HapticsPlayer,
    searchRequestToken: Int = 0,
    answers: ListAnswers = rememberListAnswers(repository),
    cardInputs: CardInputs = remember { CardInputs() },
    cardActions: CardActions? = null,
    cardPhotos: CardPhotos? = null,
    setup: @Composable () -> Unit,
) {
    val dock = remember { ComposerDock() }
    val cache = remember(enrollmentState.deviceId) { ThreadCache() }
    // Without an enrollment there is nothing below Setup.
    val hasBase = enrollmentState.isEnrolled || route != MainRoute.Setup
    // It is known here because the input bar makes room for it.
    val answeredSearch = rememberSaveable { mutableIntStateOf(0) }
    val search = key(enrollmentState.deviceId) {
        rememberConversationsBarState(searchRequestToken, canSearch = enrollmentState.isEnrolled, answeredSearch)
    }
    val isListOnTop = route == MainRoute.Conversations
    // Of the input bar below the list, which can be filled from there as well.
    var listDraft by rememberSaveable(stateSaver = Draft.Saver) { mutableStateOf(Draft()) }

    // It is as large as the root, whose coordinates the mascot has.
    val watched = dock.watcher?.let { Modifier.watchedBy(it) } ?: Modifier
    CardStack(
        modifier = watched,
        card = route.takeIf { it != MainRoute.Conversations },
        canGoBack = route is MainRoute.ThreadDetail || enrollmentState.isEnrolled,
        onBack = { onRoute(MainRoute.Conversations) },
        base = {
            if (hasBase) {
                // The list of one server is not shown for the next one.
                key(enrollmentState.deviceId) {
                    ConversationsScreen(
                        repository = repository,
                        enrollmentState = enrollmentState,
                        connectionState = connectionState,
                        search = search,
                        answers = answers,
                        isVisible = isResumed && isListOnTop,
                        dock = dock,
                        draft = listDraft.text,
                        onDraft = { listDraft = Draft(it) },
                        onOpenConversation = { id, title -> onRoute(MainRoute.ThreadDetail(id, title)) },
                        onOpenSetup = { onRoute(MainRoute.Setup) },
                    )
                }
            }
        },
        usesDock = { it is MainRoute.ThreadDetail },
        dock = {
            if (hasBase) {
                // A thread that was found has the input bar as well.
                val share by animateFloatAsState(
                    if (isListOnTop) 1f else 0f,
                    MaterialTheme.motionScheme.defaultSpatialSpec(),
                    label = "dock",
                )
                val isKeyboardOfSearch by remember(search, isListOnTop) {
                    derivedStateOf { isListOnTop && search.progress > 0f }
                }
                DockedComposer(
                    modifier = Modifier.leaving { search.progress * share },
                    isAway = isListOnTop && search.isSearching,
                    ignoresKeyboard = isKeyboardOfSearch,
                    dock = dock,
                    route = route,
                    listDraft = listDraft,
                    onListDraft = { listDraft = it },
                    speechController = speechController,
                    enrollmentState = enrollmentState,
                    hasMicPermission = hasMicPermission,
                    onRequestMicPermission = onRequestMicPermission,
                    onNewThread = { prompt, source ->
                        haptics.play(HapticCue.MESSAGE_SENT)
                        dock.watcher?.cheer()
                        repository.startAsk(text = prompt, source = source, forceNew = true)
                        onRoute(
                            MainRoute.ThreadDetail(
                                conversationId = null,
                                title = threadTitle(prompt),
                                startedAtMs = System.currentTimeMillis(),
                            ),
                        )
                    },
                )
            }
        },
    ) { card ->
        when (card) {
            MainRoute.Conversations -> Unit

            MainRoute.Setup -> setup()

            is MainRoute.ThreadDetail -> key(card.conversationId, card.startedAtMs) {
                ThreadDetailScreen(
                    conversationId = card.conversationId,
                    initialTitle = card.title,
                    isJustStarted = card.startedAtMs != null,
                    repository = repository,
                    cache = cache,
                    dock = dock,
                    enrollmentState = enrollmentState,
                    connectionState = connectionState,
                    onNavigateBack = { onRoute(MainRoute.Conversations) },
                    onOpenSetup = { onRoute(MainRoute.Setup) },
                    haptics = haptics,
                    cardInputs = cardInputs,
                    cardActions = cardActions,
                    cardPhotos = cardPhotos,
                )
            }
        }
    }
}

/** Down and out of the screen, by [part] of its height. When it is gone it can neither be touched nor heard. */
private fun Modifier.leaving(part: () -> Float): Modifier = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints)
    layout(placeable.width, placeable.height) {
        val gone = part().coerceAtLeast(0f)
        if (gone < 1f) placeable.place(0, (placeable.height * gone).roundToInt())
    }
}

/** What the shared input bar and the screens behind it know of each other. */
@Stable
internal class ComposerDock {
    /** What the bar does for the open thread. */
    var thread by mutableStateOf<ThreadInput?>(null)

    /** What a card has for the bar, until the bar has taken it. */
    var offer by mutableStateOf<ComposerOffer?>(null)

    /** With the keyboard or the navigation bar below it. */
    var height by mutableStateOf(0.dp)

    /** The part of [height] that tells which changes on a card go along. */
    var changesHeight by mutableStateOf(0.dp)

    /** Where the writing goes on, in the root. */
    var caret by mutableStateOf<Offset?>(null)

    /** Computer itself, while it is on the screen to see what happens there. */
    var watcher by mutableStateOf<MascotState?>(null)
}

/**
 * The threads that were open last, so that one opens with its text and not with an indicator. What the
 * server has is still fetched each time.
 */
internal class ThreadCache {
    private val threads = object : LinkedHashMap<Long, LoadedTurns>(SIZE, 0.75f, true) {
        override fun removeEldestEntry(eldest: Map.Entry<Long, LoadedTurns>) = size > SIZE
    }

    operator fun get(conversationId: Long?): LoadedTurns = threads[conversationId] ?: LoadedTurns()

    operator fun set(conversationId: Long?, turns: LoadedTurns) {
        if (conversationId != null && turns.turns.isNotEmpty()) threads[conversationId] = turns
    }

    private companion object {
        const val SIZE = 12
    }
}

internal class ThreadInput(
    val placeholder: String,
    val canSend: Boolean,
    val cancel: ComposerCancel?,
    /** Why text cannot go now. */
    val hint: String?,
    /** Null while what is written is no message. */
    val changes: CardChanges?,
    /** False if it did not go, so that it has to stay in the bar. */
    val onSend: (source: InputSource, message: () -> CardMessage) -> Boolean,
)

/** Lets a list scroll behind the input bar, but end above it. Read while measuring, as it follows the keyboard. */
internal class AboveDock(
    private val sides: Dp,
    private val top: Dp,
    private val dock: ComposerDock,
) : PaddingValues {
    /**
     * [ComposerDock.changesHeight] as of the last measurement of the list. That comes before the one of the bar, so in
     * a frame that draws the bar higher, the dock is ahead of the list.
     */
    var changesHeight = 0.dp
        private set

    override fun calculateLeftPadding(layoutDirection: LayoutDirection): Dp = sides
    override fun calculateRightPadding(layoutDirection: LayoutDirection): Dp = sides
    override fun calculateTopPadding(): Dp = top
    override fun calculateBottomPadding(): Dp {
        changesHeight = dock.changesHeight
        return dock.height + 8.dp
    }
}

/** What such a list has to scroll to show something: behind the input bar it cannot be seen. */
@OptIn(ExperimentalFoundationApi::class)
internal class SeenAboveDock(private val dockHeight: () -> Float) : BringIntoViewSpec {
    override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float): Float =
        super.calculateScrollDistance(offset, size, containerSize - dockHeight())
}

/** [isSpoken] as soon as a part of it was dictated. */
private data class Draft(val text: String = "", val isSpoken: Boolean = false) {
    companion object {
        val Saver = listSaver<Draft, Any>(
            save = { listOf(it.text, it.isSpoken) },
            restore = { Draft(it[0] as String, it[1] as Boolean) },
        )
    }
}

@Composable
private fun DockedComposer(
    dock: ComposerDock,
    route: MainRoute,
    listDraft: Draft,
    onListDraft: (Draft) -> Unit,
    speechController: SpeechController,
    enrollmentState: EnrollmentState,
    hasMicPermission: Boolean,
    onRequestMicPermission: () -> Unit,
    onNewThread: (text: String, source: InputSource) -> Unit,
    /** While the search has its place. */
    isAway: Boolean,
    ignoresKeyboard: Boolean,
    modifier: Modifier = Modifier,
) {
    val openThread = route as? MainRoute.ThreadDetail
    val typedInList by rememberUpdatedState(listDraft)
    var threadDraft by rememberSaveable(
        openThread?.conversationId,
        openThread?.startedAtMs,
        stateSaver = Draft.Saver,
    ) { mutableStateOf(Draft()) }
    val draft = if (openThread != null) threadDraft else listDraft
    val setDraft: (Draft) -> Unit = { if (openThread != null) threadDraft = it else onListDraft(it) }

    val dictation = rememberDictation(speechController)
    val focus = LocalFocusManager.current
    LaunchedEffect(route) {
        dictation.cancel()
        focus.clearFocus()
    }

    LaunchedEffect(isAway) { if (isAway) dictation.cancel() }

    val focusRequester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    var hint by remember(route) { mutableStateOf<String?>(null) }
    LaunchedEffect(dock.offer) {
        val offer = dock.offer ?: return@LaunchedEffect
        dock.offer = null
        setDraft(Draft(withOffer(draft.text, offer.text), draft.isSpoken))
        hint = offer.hint
        focusRequester.requestFocus()
        keyboard?.show()
    }

    LaunchedEffect(dictation.error) {
        delay(ERROR_MS)
        dictation.dismissError()
    }

    val density = LocalDensity.current
    val background = MaterialTheme.colorScheme.background
    // The keyboard of the search would lift the bar, just when it is to go down.
    val below = if (ignoresKeyboard) {
        WindowInsets.navigationBars
    } else {
        WindowInsets.ime.union(WindowInsets.navigationBars)
    }
    Box(
        modifier
            .then(if (isAway) Modifier.clearAndSetSemantics {} else Modifier)
            .onSizeChanged { dock.height = with(density) { it.height.toDp() } }
            // What scrolls behind the bar fades out, so that nothing can be read below it.
            .drawBehind {
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, background), endY = FADE.toPx()))
            }
            .windowInsetsPadding(below)
            .padding(horizontal = 12.dp, vertical = 8.dp),
    ) {
        val thread = dock.thread.takeIf { openThread != null }
        Composer(
            text = draft.text,
            onTextChange = { setDraft(Draft(it, draft.isSpoken && it.isNotBlank())) },
            placeholder = hint?.takeIf { thread?.cancel == null } ?: thread?.placeholder ?: SharedCopy.shared.ask.placeholder,
            onSend = {
                val source = if (draft.isSpoken) InputSource.VOICE else InputSource.TYPED
                val prompt = draft.text.trim()
                val isSent = when {
                    openThread == null -> true.also { onNewThread(prompt, source) }
                    thread == null -> false
                    else -> thread.onSend(source) { thread.changes?.messageOf(prompt) ?: CardMessage(prompt) }
                }
                if (isSent) {
                    setDraft(Draft())
                    hint = null
                }
            },
            onDictate = {
                if (hasMicPermission) {
                    dictation.start(enrollmentState.preferredLanguageTag) { heard ->
                        val typed = if (openThread != null) threadDraft.text else typedInList.text
                        val both = listOf(typed.trimEnd(), heard).filter(String::isNotBlank)
                        setDraft(Draft(both.joinToString(" "), isSpoken = true))
                    }
                } else {
                    onRequestMicPermission()
                }
            },
            enabled = enrollmentState.isEnrolled,
            canSend = thread?.canSend != false,
            listening = if (dictation.isListening) {
                ComposerListening(dictation.transcript, { dictation.level }, onStop = dictation::stop)
            } else {
                null
            },
            cancel = thread?.cancel,
            notice = dictation.error?.let { ComposerNotice(it, isError = true) }
                ?: thread?.hint?.takeIf { draft.text.isNotBlank() }?.let { ComposerNotice(it, isError = false) },
            changes = composerChanges(thread?.changes, draft.text),
            onChangesHeight = { dock.changesHeight = it },
            focusRequester = focusRequester,
            onCaret = { dock.caret = it },
        )
    }
}

private val FADE = 44.dp
private const val ERROR_MS = 6_000L

/** For a host that is never made anew. */
@Composable
private fun rememberListAnswers(repository: HeyComputerBackend): ListAnswers {
    val scope = rememberCoroutineScope()
    return remember(repository) { ListAnswers(repository, scope) }
}
