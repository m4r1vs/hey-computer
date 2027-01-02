package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.MainRoute
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.LoadedTurns
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.WaveBar
import io.github.m4r1vs.heycomputer.ui.components.rememberMascotState
import io.github.m4r1vs.heycomputer.ui.composer.BarWave
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.composer.ComposerAction
import io.github.m4r1vs.heycomputer.ui.composer.ComposerCancel
import io.github.m4r1vs.heycomputer.ui.composer.ComposerListening
import io.github.m4r1vs.heycomputer.ui.composer.ComposerNotice
import io.github.m4r1vs.heycomputer.ui.composer.ComposerOffer
import io.github.m4r1vs.heycomputer.ui.composer.Waves
import io.github.m4r1vs.heycomputer.ui.composer.composerChanges
import io.github.m4r1vs.heycomputer.ui.composer.composerState
import io.github.m4r1vs.heycomputer.ui.composer.rememberDictation
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardMessage
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.withOffer
import io.github.m4r1vs.heycomputer.wire.InputSource
import kotlinx.coroutines.delay

/** The list with a thread or [setup] over it. A conversation starts in the overlay, so only a thread has an input bar. */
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
    val cache = remember(enrollmentState.deviceId) { ThreadCache() }
    // Without an enrollment there is nothing below Setup.
    val hasBase = enrollmentState.isEnrolled || route != MainRoute.Setup
    val answeredSearch = rememberSaveable { mutableIntStateOf(0) }
    val search = key(enrollmentState.deviceId) {
        rememberConversationsBarState(searchRequestToken, canSearch = enrollmentState.isEnrolled, answeredSearch)
    }
    val isListOnTop = route == MainRoute.Conversations

    CardStack(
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
                        onOpenConversation = { id, title -> onRoute(MainRoute.ThreadDetail(id, title)) },
                        onOpenSetup = { onRoute(MainRoute.Setup) },
                    )
                }
            }
        },
    ) { card ->
        when (card) {
            MainRoute.Conversations -> Unit

            MainRoute.Setup -> setup()

            is MainRoute.ThreadDetail -> key(card.conversationId) {
                val dock = remember { ComposerDock() }
                ThreadDetailScreen(
                    conversationId = card.conversationId,
                    initialTitle = card.title,
                    isVisible = isResumed && route == card,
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
                ) {
                    DockedComposer(
                        dock = dock,
                        isOnTop = route == card,
                        speechController = speechController,
                        enrollmentState = enrollmentState,
                        hasMicPermission = hasMicPermission,
                        onRequestMicPermission = onRequestMicPermission,
                        haptics = haptics,
                    )
                }
            }
        }
    }
}

/** What the input bar and the thread behind it know of each other. */
@Stable
internal class ComposerDock {
    /** What the bar does for the thread. */
    var thread by mutableStateOf<ThreadInput?>(null)

    /** What a card has for the bar, until the bar has taken it. */
    var offer by mutableStateOf<ComposerOffer?>(null)

    /** What went wrong with something that was sent or asked for. Said for a while. */
    var problem by mutableStateOf<String?>(null)

    /** It did not go after all, and the bar does not have it any more. */
    fun giveBack(text: String, problem: String) {
        offer = ComposerOffer(text, hint = null)
        this.problem = problem
    }

    /** With the keyboard or the navigation bar below it. */
    var height by mutableStateOf(0.dp)

    /** The part of [height] that tells which changes on a card go along. */
    var changesHeight by mutableStateOf(0.dp)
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
    /** What the turn that is shown is at, if there is one, and its newest step. */
    val turn: WaveBar.State?,
    val step: String?,
    val placeholder: String,
    val canSend: Boolean,
    /** What the button does with text. */
    val sendAs: ComposerAction,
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
    /** False while the thread slides out. */
    isOnTop: Boolean,
    speechController: SpeechController,
    enrollmentState: EnrollmentState,
    hasMicPermission: Boolean,
    onRequestMicPermission: () -> Unit,
    haptics: HapticsPlayer,
    modifier: Modifier = Modifier,
) {
    var draft by rememberSaveable(stateSaver = Draft.Saver) { mutableStateOf(Draft()) }

    val dictation = rememberDictation(speechController)
    val focus = LocalFocusManager.current
    LaunchedEffect(isOnTop) {
        if (isOnTop) return@LaunchedEffect
        dictation.cancel()
        focus.clearFocus()
    }

    val focusRequester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    var hint by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(dock.offer) {
        val offer = dock.offer ?: return@LaunchedEffect
        dock.offer = null
        draft = Draft(withOffer(draft.text, offer.text), draft.isSpoken)
        hint = offer.hint
        focusRequester.requestFocus()
        keyboard?.show()
    }

    LaunchedEffect(dictation.error) {
        delay(ERROR_MS)
        dictation.dismissError()
    }

    LaunchedEffect(dock.problem) {
        delay(ERROR_MS)
        dock.problem = null
    }

    val mascot = rememberMascotState()
    val wave = remember { BarWave(mascot) }
    var isWriting by remember { mutableStateOf(false) }
    dock.thread?.let { thread ->
        // The assistant may be open on top of this, with a wave of its own for the same turn.
        val isInFront = LocalWindowInfo.current.isWindowFocused
        val state = composerState(thread.turn, dictation.isListening, draft.text, isWriting)
        Waves(wave, state, thread.step, if (isInFront) haptics else NoOpHapticsPlayer)
    }

    val density = LocalDensity.current
    val background = MaterialTheme.colorScheme.background
    Box(
        modifier
            .fillMaxWidth()
            .onSizeChanged { dock.height = with(density) { it.height.toDp() } }
            // What scrolls behind the bar fades out, so that nothing can be read below it.
            .drawBehind {
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, background), endY = FADE.toPx()))
            }
            .windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars))
                        .padding(start = 12.dp, end = 12.dp, top = FACE_ABOVE, bottom = 8.dp)
            .onFocusChanged { isWriting = it.hasFocus },
    ) {
        val thread = dock.thread
        Composer(
            wave = wave,
            text = draft.text,
            onTextChange = { draft = Draft(it, draft.isSpoken && it.isNotBlank()) },
            placeholder = hint?.takeIf { thread?.cancel == null } ?: thread?.placeholder ?: SharedCopy.shared.ask.placeholder,
            onSend = {
                val source = if (draft.isSpoken) InputSource.VOICE else InputSource.TYPED
                val prompt = draft.text.trim()
                val isSent = thread != null &&
                    thread.onSend(source) { thread.changes?.messageOf(prompt) ?: CardMessage(prompt) }
                if (isSent) {
                    draft = Draft()
                    hint = null
                }
            },
            onDictate = {
                if (hasMicPermission) {
                    dictation.start(enrollmentState.preferredLanguageTag) { heard ->
                        val both = listOf(draft.text.trimEnd(), heard).filter(String::isNotBlank)
                        draft = Draft(both.joinToString(" "), isSpoken = true)
                    }
                } else {
                    onRequestMicPermission()
                }
            },
            enabled = enrollmentState.isEnrolled,
            canSend = thread?.canSend != false,
            sendAs = thread?.sendAs ?: ComposerAction.SEND,
            listening = if (dictation.isListening) {
                ComposerListening(dictation.transcript, { dictation.level }, onStop = dictation::stop)
            } else {
                null
            },
            cancel = thread?.cancel,
            notice = (dictation.error ?: dock.problem)?.let { ComposerNotice(it, isError = true) }
                ?: thread?.hint?.takeIf { draft.text.isNotBlank() }?.let { ComposerNotice(it, isError = false) },
            changes = composerChanges(thread?.changes, draft.text),
            onChangesHeight = { dock.changesHeight = it },
            focusRequester = focusRequester,
            // The same small tick as in the overlay.
            onPoke = { haptics.play(HapticCue.PICKER_TICK) },
        )
    }
}

private val FADE = 44.dp

/** As high as the face is above the bar, so that the thread ends above it. */
private val FACE_ABOVE = 40.dp
private const val ERROR_MS = 6_000L

/** For a host that is never made anew. */
@Composable
private fun rememberListAnswers(repository: HeyComputerBackend): ListAnswers {
    val scope = rememberCoroutineScope()
    return remember(repository) { ListAnswers(repository, scope) }
}
