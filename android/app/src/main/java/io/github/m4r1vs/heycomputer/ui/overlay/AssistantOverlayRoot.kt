package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.GenericShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Timer
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.assistant.PickerConversation
import io.github.m4r1vs.heycomputer.assistant.goesOnFrom
import io.github.m4r1vs.heycomputer.assistant.repliesToATurn
import io.github.m4r1vs.heycomputer.data.NO_CONNECTION
import io.github.m4r1vs.heycomputer.ui.card.CardHost
import io.github.m4r1vs.heycomputer.ui.card.rememberPhotosWhileShown
import io.github.m4r1vs.heycomputer.ui.components.MascotState
import io.github.m4r1vs.heycomputer.ui.components.Mood
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.WaveSwimmer
import io.github.m4r1vs.heycomputer.ui.components.WavyProgress
import io.github.m4r1vs.heycomputer.ui.components.watchedBy
import io.github.m4r1vs.heycomputer.ui.composer.Composer
import io.github.m4r1vs.heycomputer.ui.composer.ComposerAction
import io.github.m4r1vs.heycomputer.ui.composer.ComposerCancel
import io.github.m4r1vs.heycomputer.ui.composer.ComposerListening
import io.github.m4r1vs.heycomputer.ui.composer.ComposerNotice
import io.github.m4r1vs.heycomputer.ui.composer.ComposerOffer
import io.github.m4r1vs.heycomputer.ui.composer.composerChanges
import io.github.m4r1vs.heycomputer.ui.composer.speechLevel
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.widget.CardActions
import io.github.m4r1vs.heycomputer.widget.CardChanges
import io.github.m4r1vs.heycomputer.widget.CardInputs
import io.github.m4r1vs.heycomputer.widget.CardPhotos
import io.github.m4r1vs.heycomputer.widget.replacedCards
import io.github.m4r1vs.heycomputer.widget.withOffer
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import io.github.m4r1vs.heycomputer.wire.WidgetSpec
import kotlinx.coroutines.delay

@Composable
fun AssistantOverlayRoot(
    state: OverlayUiState,
    sessionEpoch: Long,
    onDismiss: () -> Unit,
    onTapToEdit: () -> Unit,
    onStopListening: () -> Unit,
    onDraftChanged: (String) -> Unit,
    onSubmitTyped: (String) -> Unit,
    /** What a card asks when it is pressed. */
    onCardPrompt: (String) -> Unit,
    onStartFollowUpVoice: (turnId: Long, conversationId: Long?) -> Unit,
    onSwitchToTyping: () -> Unit,
    onStartVoiceFromEditing: () -> Unit,
    onAnswerQuestion: (String) -> Unit,
    onCancelTurn: () -> Unit,
    onRetry: () -> Unit,
    onDownloadModelRetry: () -> Unit,
    onOpenSetup: () -> Unit,
    onGrantMicrophone: () -> Unit,
    onOpenInApp: (conversationId: Long?) -> Unit,
    onOpenLink: (url: String) -> Unit,
    modifier: Modifier = Modifier,
    isConnected: Boolean = true,
    onSendLocalPromptToAssistant: () -> Unit = {},
    onCancelAutoDismiss: () -> Unit = {},
    pickerConversations: List<PickerConversation> = emptyList(),
    isPickerLoading: Boolean = false,
    onPushedBack: () -> Unit = {},
    onPickerEngaged: () -> Unit = {},
    onPickerHover: (Long?) -> Unit = {},
    onPickerHoverSearchConversations: () -> Unit = {},
    onPickerCancelled: () -> Unit = {},
    onSelectPickedConversation: (PickerConversation) -> Unit = {},
    onOpenConversationsSeamless: () -> Unit = {},
    onOpenSearchConversationsSeamless: () -> Unit = {},
    haptics: HapticsPlayer = NoOpHapticsPlayer,
    cardInputs: CardInputs = remember { CardInputs() },
    cardActions: CardActions? = null,
    cardPhotos: CardPhotos? = null,
    onCardStartsTurn: () -> Unit = {},
    /** The turn whose cards the input bar can tell about, although its answer may not be shown any more. */
    answerWithCards: Pair<Long, List<WidgetSpec>>? = null,
) {
    val focusRequester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    var focusRequests by remember(sessionEpoch) { mutableIntStateOf(0) }

    // The first thing a session does is listen, at the edge. Once it did something else, or for a
    // follow-up, it listens in the input bar.
    var hasLeftEdge by remember(sessionEpoch) { mutableStateOf(false) }
    val isAtEdge = state is OverlayUiState.Listening && state.replyToTurnId == null && !hasLeftEdge
    SideEffect { if (!isAtEdge) hasLeftEdge = true }
    val morph = remember(sessionEpoch) { EdgeMorphState() }
    LaunchedEffect(morph) { morph.emerge() }
    LaunchedEffect(morph, isAtEdge) { if (!isAtEdge) morph.leaveEdge() }

    val scope = rememberCoroutineScope()
    val mascot = remember(sessionEpoch) { MascotState(scope) }
    val perchSpec = MaterialTheme.motionScheme.defaultSpatialSpec<Float>()
    val perch = remember(sessionEpoch) { MascotPerch(scope, perchSpec) }
    val swimmer = remember(sessionEpoch) { WaveSwimmer() }
    var caret by remember(sessionEpoch) { mutableStateOf<Offset?>(null) }
    var isWriting by remember(sessionEpoch) { mutableStateOf(false) }
    val current by rememberUpdatedState(state)
    LaunchedEffect(mascot) {
        mascot.level = { (current as? OverlayUiState.Listening)?.rmsDb?.let(::speechLevel) ?: 0f }
    }
    // Its eyes close when it would go back into the edge.
    val isPushedIn = isAtEdge && morph.rightCommitted
    SideEffect {
        mascot.mood = if (isPushedIn) Mood.ASLEEP else state.mascotCue(isWriting).mood
        // It leaps into the wave from where it is, and only out of the drop it gets to the card first.
        if (!state.isInTheWave || perch.edge == null) perch.standOn(if (state.hasCard) state::class else InputBar)
    }

    LaunchedEffect(state is OverlayUiState.Editing, focusRequests) {
        if (state is OverlayUiState.Editing || focusRequests > 0) {
            focusRequester.requestFocus()
            keyboard?.show()
        }
    }

    // The server lists an answered question only once the turn is loaded anew, so the finished card gets it from here.
    val streaming = state as? OverlayUiState.Streaming
    val answers = remember(sessionEpoch, streaming?.turnId ?: (state as? OverlayUiState.Completed)?.turnId) {
        mutableStateMapOf<String, String>()
    }
    val lostAnswer = streaming?.lostAnswer
    LaunchedEffect(answers, lostAnswer) {
        if (lostAnswer != null) streaming?.pendingQuestion?.let { answers.remove(it.question) }
    }
    LaunchedEffect(answers, streaming?.clearedQuestion) {
        // Another device was faster.
        val (asked, answer) = streaming?.clearedQuestion ?: return@LaunchedEffect
        if (answers[asked.question]?.trim() != answer.trim()) answers.remove(asked.question)
    }

    // What a card has for the composer.
    var offer by remember(sessionEpoch) { mutableStateOf<ComposerOffer?>(null) }

    // Sent from the input bar, and back in it with the reason if it did not go.
    var written by remember(sessionEpoch) { mutableStateOf<Pair<PendingQuestion, String>?>(null) }
    val writtenAnswer = written?.let { (asked, text) ->
        // Still there when the question is over, for its card to show. Never for the next question.
        text.takeIf { (streaming?.pendingQuestion ?: asked) == asked }
    }
    var problem by remember(sessionEpoch) { mutableStateOf<String?>(null) }
    LaunchedEffect(lostAnswer) {
        if (lostAnswer == null || writtenAnswer != lostAnswer.text) return@LaunchedEffect
        written = null
        offer = ComposerOffer(lostAnswer.text, hint = null)
        focusRequests++
        problem = lostAnswer.problem
        delay(PROBLEM_MS)
        problem = null
    }
    val prompt by rememberUpdatedState(onCardPrompt)
    val startTurn by rememberUpdatedState(onCardStartsTurn)
    val turn = when (state) {
        is OverlayUiState.Streaming -> state.turnId to state.widgets
        is OverlayUiState.Completed -> state.turnId to state.widgets
        else -> null
    }
    // A turn that is still being loaded has no number to answer to.
    val canSend = state is OverlayUiState.Completed && state.turnId > 0L && !state.isLoadingDetails
    val conversationId = (state as? OverlayUiState.Completed)?.conversationId ?: streaming?.conversationId
    val photos = rememberPhotosWhileShown(cardPhotos, sessionEpoch)
    val cards = remember(cardInputs, cardActions, photos, conversationId, canSend, turn) {
        CardHost(
            inputs = cardInputs,
            isAnswering = !canSend,
            conversationId = conversationId,
            actions = cardActions,
            photos = photos,
            replaced = replacedCards(listOfNotNull(turn?.first?.let { it to turn.second })),
            onPrompt = { prompt(it) },
            onCompose = { text, hint ->
                offer = ComposerOffer(text, hint)
                focusRequests++
            },
            onStart = { startTurn() },
        )
    }

    var changesHeight by remember { mutableStateOf(0.dp) }
    val changes = remember(cardInputs, answerWithCards) { CardChanges(cardInputs, listOfNotNull(answerWithCards)) }

    val scrimTarget = when {
        morph.isFlickExpanding -> 0f
        morph.pickerEngaged && !morph.inCancelZone -> 0.56f
        isAtEdge -> 0.12f
        else -> 0.32f
    }
    val scrim by animateFloatAsState(scrimTarget, label = "assistantScrim")
    val typeInstead: () -> Unit = {
        when (state) {
            is OverlayUiState.Listening -> onTapToEdit()
            OverlayUiState.PermissionNeeded,
            is OverlayUiState.ModelDownloading,
            is OverlayUiState.Error,
            -> onSwitchToTyping()
            is OverlayUiState.Completed -> focusRequests++
            else -> Unit
        }
    }

    val answer: (String) -> Unit = {
        problem = null
        streaming?.pendingQuestion?.let { asked -> answers[asked.question] = it }
        onAnswerQuestion(it)
    }

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .drawBehind { drawRect(Color.Black, alpha = scrim * morph.out.coerceIn(0f, 1f)) }
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = {
                    if (!morph.isTouching && !morph.pickerEngaged && !morph.isFlickExpanding) {
                        onDismiss()
                    }
                },
            )
            .watchedBy(mascot, canPoke = false),
    ) {
        // A card that fills it gets lower from below, so that the next row to tick stays under the finger.
        val maxContentHeight = { maxHeight * 0.62f - changesHeight }

        // Below the content, which appears on it.
        EdgeMorph(
            state = morph,
            mascot = mascot,
            level = { (state as? OverlayUiState.Listening)?.rmsDb?.let(::speechLevel) ?: 0f },
            isListening = isAtEdge,
            onOpen = onTapToEdit,
            onBeat = { haptics.play(HapticCue.LISTENING_BEAT) },
            pickerConversations = pickerConversations,
            onSwipeDownThreshold = { haptics.play(HapticCue.SWIPE_COMMIT) },
            onPushBackThreshold = { haptics.play(HapticCue.SWIPE_COMMIT) },
            onPushedBack = onPushedBack,
            onRetreated = onDismiss,
            onPickerEngaged = onPickerEngaged,
            onPickerHover = onPickerHover,
            onPickerHoverSearchConversations = onPickerHoverSearchConversations,
            onCancelLatchChanged = { inCancelZone ->
                haptics.play(if (inCancelZone) HapticCue.SWIPE_COMMIT else HapticCue.PICKER_OPEN)
            },
            onPickerCancelled = onPickerCancelled,
            onSelectPickedConversation = onSelectPickedConversation,
            onOpenConversationsSeamless = onOpenConversationsSeamless,
            onOpenSearchConversationsSeamless = onOpenSearchConversationsSeamless,
        )

        ConversationPicker(
            state = morph,
            conversations = pickerConversations,
            isLoading = isPickerLoading,
        )

        if (!isAtEdge) {
            key(sessionEpoch) {
                MascotLayer(
                    state = state,
                    mascot = mascot,
                    perch = perch,
                    morph = morph,
                    swimmer = swimmer,
                    hasInput = state.hasInput,
                    notice = (state as? OverlayUiState.Editing)?.infoBanner?.takeIf { it.isNotBlank() },
                    screenWidth = constraints.maxWidth.toFloat(),
                    isWriting = isWriting,
                    caret = { caret },
                    // The same small tick as for a row of the picker.
                    onPoke = { haptics.play(HapticCue.PICKER_TICK) },
                )
            }
            Column(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .windowInsetsPadding(
                        WindowInsets.ime.union(WindowInsets.navigationBars).union(WindowInsets.statusBars),
                    )
                    .padding(SIDE)
                    .onGloballyPositioned { morph.target = it.boundsInRoot() }
                    .graphicsLayer { alpha = morph.contentAlpha },
            ) {
                key(sessionEpoch) {
                    OverlayCard(
                        state = state,
                        onSwipeUp = typeInstead,
                        isMorphingFromPicker = morph.isPickerMorphing,
                        pickerMorphRect = morph.currentPickerMorphRect,
                        cardTargetRect = morph.cardTarget,
                        pickerMorphProgress = morph.flowed,
                        onCardBounds = { morph.cardTarget = it },
                        perch = perch,
                        modifier = Modifier.weight(1f, fill = false),
                    ) { current ->
                        when (current) {
                            OverlayUiState.NotEnrolled -> NotEnrolledCard(
                                onOpenSetup = onOpenSetup,
                            )

                            OverlayUiState.PermissionNeeded -> PermissionNeededCard(
                                onGrantMicrophone = onGrantMicrophone,
                                onSwitchToTyping = onSwitchToTyping,
                            )

                            is OverlayUiState.ModelDownloading -> ModelDownloadingCard(
                                state = current,
                                onSwitchToTyping = onSwitchToTyping,
                                onRetry = onDownloadModelRetry,
                            )

                            is OverlayUiState.Listening, is OverlayUiState.Editing -> Unit

                            is OverlayUiState.Streaming -> StreamingCard(
                                state = current,
                                cards = cards,
                                maxContentHeight = maxContentHeight,
                                writtenAnswer = writtenAnswer,
                                onAnswerQuestion = answer,
                                onStop = onCancelTurn,
                                onOpenInApp = onOpenInApp,
                                onOpenLink = onOpenLink,
                                haptics = haptics,
                                swimmer = swimmer,
                            )

                            is OverlayUiState.Completed -> CompletedCard(
                                state = current,
                                cards = cards,
                                answeredHere = answers.map { (question, answer) ->
                                    StatusNote(0L, StatusNoteKind.QUESTION, question, answer)
                                },
                                maxContentHeight = maxContentHeight,
                                onOpenInApp = onOpenInApp,
                                onOpenLink = onOpenLink,
                            )

                            is OverlayUiState.LocalActionConfirmed -> LocalActionConfirmedCard(
                                state = current,
                                onSendToAssistant = onSendLocalPromptToAssistant,
                                onCancelAutoDismiss = onCancelAutoDismiss,
                            )

                            is OverlayUiState.Error -> ErrorCard(
                                state = current,
                                onRetry = onRetry,
                                onReEnroll = onOpenSetup,
                                onSwitchToTyping = onSwitchToTyping,
                            )
                        }
                    }

                    if (state.hasInput) {
                        val composerModifier = if (morph.isPickerMorphing) {
                            val t = morph.flowed.coerceIn(0f, 1f)
                            Modifier.graphicsLayer {
                                alpha = t.within(0.40f, 0.88f)
                                translationY = (1f - t.within(0.36f, 0.94f)) * 20.dp.toPx()
                            }
                        } else {
                            Modifier
                        }
                        Box(composerModifier.onFocusChanged { isWriting = it.hasFocus }) {
                            OverlayComposer(
                                state = state,
                                focusRequester = focusRequester,
                                offer = offer,
                                onOfferTaken = { offer = null },
                                changes = changes,
                                onChangesHeight = { changesHeight = it },
                                onTapToEdit = onTapToEdit,
                                onStopListening = onStopListening,
                                onDraftChanged = onDraftChanged,
                                onSubmitTyped = onSubmitTyped,
                                onAnswer = {
                                    written = streaming?.pendingQuestion?.to(it.trim())
                                    answer(it)
                                },
                                problem = problem,
                                isConnected = isConnected,
                                isCardStarting = cardActions?.isStarting == true,
                                onStartFollowUpVoice = onStartFollowUpVoice,
                                onStartVoiceFromEditing = onStartVoiceFromEditing,
                                onCancelTurn = onCancelTurn,
                                onListeningBeat = { haptics.play(HapticCue.LISTENING_BEAT) },
                                onCaret = { caret = it },
                                onBarPlaced = { perch.place(InputBar, it) },
                            )
                        }
                    }
                }
            }
        }

        FlickExpandWash(state = morph)
    }
}

/** Whether the input bar belongs to it. The other states offer to type in their cards. */
private val OverlayUiState.hasInput: Boolean
    get() = when (this) {
        is OverlayUiState.Listening,
        is OverlayUiState.Editing,
        is OverlayUiState.Streaming,
        is OverlayUiState.Completed,
        -> true

        OverlayUiState.NotEnrolled,
        OverlayUiState.PermissionNeeded,
        is OverlayUiState.ModelDownloading,
        is OverlayUiState.LocalActionConfirmed,
        is OverlayUiState.Error,
        -> false
    }

/** Around the card and the input bar. */
private val SIDE = 12.dp

private const val PROBLEM_MS = 6_000L

/** What the mascot stands on without a card, which stands for its own class. */
private data object InputBar

/** Whether there is a card, and not just the input bar. */
private val OverlayUiState.hasCard: Boolean
    get() = this !is OverlayUiState.Listening && this !is OverlayUiState.Editing

/** The card above the input bar, which nothing but the input bar itself goes without. */
@Composable
private fun OverlayCard(
    state: OverlayUiState,
    onSwipeUp: () -> Unit,
    isMorphingFromPicker: Boolean,
    pickerMorphRect: Rect?,
    cardTargetRect: Rect?,
    pickerMorphProgress: Float,
    onCardBounds: (Rect) -> Unit,
    perch: MascotPerch,
    modifier: Modifier = Modifier,
    content: @Composable (OverlayUiState) -> Unit,
) {
    val swipeUp by rememberUpdatedState(onSwipeUp)
    val motion = MaterialTheme.motionScheme
    AnimatedContent(
        targetState = state,
        modifier = modifier,
        transitionSpec = {
            // It rises from behind the input bar.
            (fadeIn(motion.defaultEffectsSpec()) +
                slideInVertically(motion.defaultSpatialSpec()) { it / 4 } +
                scaleIn(motion.defaultSpatialSpec(), 0.92f, TransformOrigin(0.5f, 1f)))
                .togetherWith(fadeOut(motion.fastEffectsSpec()))
                .using(SizeTransform(clip = false))
        },
        contentAlignment = Alignment.BottomCenter,
        contentKey = {
            if (it is OverlayUiState.Listening || it is OverlayUiState.Editing) null else it::class
        },
        label = "assistantOverlayContent",
    ) { current ->
        if (!current.hasCard) {
            Spacer(Modifier.fillMaxWidth())
            return@AnimatedContent
        }
        DisposableEffect(perch) { onDispose { perch.forget(current::class) } }
        // Measure on the untranslated wrapper so graphicsLayer morph offsets never feed back into
        // cardTargetRect.
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = if (current.hasInput) 8.dp else 0.dp)
                .onGloballyPositioned {
                    val bounds = it.boundsInRoot()
                    onCardBounds(bounds)
                    perch.place(current::class, bounds.top)
                },
        ) {
            val morphingModifier = when {
                isMorphingFromPicker && pickerMorphRect != null && cardTargetRect != null -> {
                    val morphRect = pickerMorphRect
                    val targetRect = cardTargetRect
                    Modifier.graphicsLayer {
                        translationX = morphRect.left - targetRect.left
                        translationY = morphRect.top - targetRect.top
                        val width = morphRect.width.coerceAtLeast(1f)
                        val height = morphRect.height.coerceAtLeast(1f)
                        val cornerPx = ShapeDefaults.ExtraLarge.topStart.toPx(Size(width, height), this)
                        clip = true
                        shape = GenericShape { _, _ ->
                            addRoundRect(
                                RoundRect(
                                    left = 0f,
                                    top = 0f,
                                    right = width,
                                    bottom = height,
                                    cornerRadius = CornerRadius(cornerPx, cornerPx),
                                ),
                            )
                        }
                        alpha = pickerMorphProgress.within(0.28f, 0.72f)
                    }
                }

                isMorphingFromPicker -> {
                    // Frame 1 before cardTargetRect is measured: stay invisible under the morph shell.
                    Modifier.graphicsLayer { alpha = 0f }
                }

                else -> Modifier
            }

            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .then(morphingModifier)
                    // Consume taps inside the card so they do not bubble to the dismiss scrim.
                    .pointerInput(Unit) { detectTapGestures { } }
                    .pointerInput(Unit) {
                        var dragged = 0f
                        detectVerticalDragGestures(
                            onDragStart = { dragged = 0f },
                            onDragEnd = { if (dragged <= -40.dp.toPx()) swipeUp() },
                        ) { _, amount -> dragged += amount }
                    },
                shape = ShapeDefaults.ExtraLarge,
                color = if (isMorphingFromPicker) {
                    Color.Transparent
                } else {
                    MaterialTheme.colorScheme.surfaceContainerHigh
                },
                shadowElevation = if (isMorphingFromPicker) 0.dp else 6.dp,
            ) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.CenterHorizontally)
                            .padding(top = 8.dp)
                            .size(width = 32.dp, height = 4.dp)
                            .clip(CircleShape)
                            .background(MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f)),
                    )
                    content(current)
                }
            }
        }
    }
}

/** The input bar of the app, for what the assistant does right now. */
@Composable
private fun OverlayComposer(
    state: OverlayUiState,
    focusRequester: FocusRequester,
    offer: ComposerOffer?,
    onOfferTaken: () -> Unit,
    changes: CardChanges,
    onChangesHeight: (Dp) -> Unit,
    onTapToEdit: () -> Unit,
    onStopListening: () -> Unit,
    onDraftChanged: (String) -> Unit,
    onSubmitTyped: (String) -> Unit,
    onAnswer: (String) -> Unit,
    /** Why the last answer is back in the bar. */
    problem: String?,
    isConnected: Boolean,
    isCardStarting: Boolean,
    onStartFollowUpVoice: (turnId: Long, conversationId: Long?) -> Unit,
    onStartVoiceFromEditing: () -> Unit,
    onCancelTurn: () -> Unit,
    onListeningBeat: () -> Unit,
    onCaret: (Offset?) -> Unit,
    onBarPlaced: (top: Float) -> Unit,
) {
    val completed = state as? OverlayUiState.Completed
    val editing = state as? OverlayUiState.Editing
    val listening = state as? OverlayUiState.Listening
    val streaming = state as? OverlayUiState.Streaming
    // What is said next to a turn, or after it: the answer may come while it is being written.
    var next by rememberSaveable { mutableStateOf("") }
    var hint by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(offer) {
        if (offer == null) return@LaunchedEffect
        next = withOffer(next, offer.text)
        hint = offer.hint
        onOfferTaken()
    }
    val last = remember { arrayOf<OverlayUiState?>(null) }
    LaunchedEffect(state) {
        if (!state.goesOnFrom(last[0])) {
            next = streaming?.draft.orEmpty()
            hint = null
        }
        last[0] = state
    }
    val isAsked = streaming?.pendingQuestion != null
    val text = editing?.draftText ?: if (completed != null || streaming != null) next else ""
    val focusManager = LocalFocusManager.current

    val words = SharedCopy.shared
    Composer(
        text = text,
        onTextChange = { if (completed != null || streaming != null) next = it else onDraftChanged(it) },
        placeholder = when {
            isAsked -> words.turn.answerHint
            // What is sent while Computer works steers it at once: the overlay has no place for what waits.
            streaming != null -> "${words.composer.nudge} ${words.brand.ai}…"
            completed != null && hint != null -> hint.orEmpty()
            else -> words.ask.placeholder
        },
        onSend = {
            // The bar stays open, but the keyboard would cover what happens now.
            focusManager.clearFocus()
            next = ""
            if (isAsked) onAnswer(text) else onSubmitTyped(text)
        },
        onDictate = {
            if (completed != null) {
                onStartFollowUpVoice(completed.turnId, completed.conversationId)
            } else if (streaming?.turnId != null) {
                // The daemon takes it as the answer to the question.
                onStartFollowUpVoice(streaming.turnId, streaming.conversationId)
            } else {
                onStartVoiceFromEditing()
            }
        },
        // Taps beside the text do not close the assistant.
        modifier = Modifier.pointerInput(Unit) { detectTapGestures { } },
        enabled = streaming == null || streaming.canBeNudged || streaming.canBeAnswered,
        // A nudge that waits for the connection would look as if the turn had stopped.
        canSend = if (streaming != null) isConnected && !streaming.isSubmittingAnswer else !(isCardStarting && state.repliesToATurn),
        sendAs = if (isAsked) ComposerAction.ANSWER else ComposerAction.SEND,
        listening = listening?.let {
            ComposerListening(
                transcript = it.partialText,
                level = { speechLevel(it.rmsDb) },
                onStop = onStopListening,
                stopLabel = "Stop listening and send",
                onEdit = onTapToEdit,
                onBeat = onListeningBeat,
            )
        },
        cancel = streaming?.let {
            ComposerCancel(
                isReady = it.turnId != null && !it.isCancelling,
                onCancel = onCancelTurn,
            )
        },
        notice = problem?.let { ComposerNotice(it, isError = true) } ?: when {
            streaming == null -> editing?.infoBanner?.takeIf { it.isNotBlank() }
            text.isBlank() || streaming.isCancelling || isConnected -> null
            else -> NO_CONNECTION
        }?.let { ComposerNotice(it, isError = false) },
        changes = composerChanges(changes, text),
        onChangesHeight = onChangesHeight,
        focusRequester = focusRequester,
        onCaret = onCaret,
        barModifier = Modifier.onGloballyPositioned { onBarPlaced(it.boundsInRoot().top) },
        speaker = (MASCOT_INSET - SIDE).takeUnless { state.hasCard },
    )
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun NotEnrolledCard(
    onOpenSetup: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 16.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.Rounded.Settings,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
            )
            Spacer(modifier = Modifier.width(10.dp))
            Text(
                text = "Set up Hey Computer",
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.weight(1f),
            )
        }
        Spacer(modifier = Modifier.height(6.dp))
        Text(
            text = "Enroll this device with your Hey Computer server to use the voice overlay.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.height(14.dp))
        Button(
            onClick = onOpenSetup,
            shapes = ButtonDefaults.shapes(),
            modifier = Modifier.align(Alignment.End),
        ) {
            Text(text = "Open Setup")
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PermissionNeededCard(
    onGrantMicrophone: () -> Unit,
    onSwitchToTyping: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 16.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.Rounded.MicOff,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.primary,
            )
            Spacer(modifier = Modifier.width(10.dp))
            Text(
                text = "Microphone permission needed",
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.weight(1f),
            )
        }
        Spacer(modifier = Modifier.height(6.dp))
        Text(
            text = "Grant microphone access for on-device speech recognition, or type your prompt instead.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.height(14.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
        ) {
            FilledTonalButton(
                onClick = onSwitchToTyping,
                shapes = ButtonDefaults.shapes(),
            ) {
                Text(text = "Type instead")
            }
            Button(
                onClick = onGrantMicrophone,
                shapes = ButtonDefaults.shapes(),
            ) {
                Text(text = "Grant Microphone")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ModelDownloadingCard(
    state: OverlayUiState.ModelDownloading,
    onSwitchToTyping: () -> Unit,
    onRetry: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 16.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (state.progressPercent == null) {
                LoadingIndicator(modifier = Modifier.size(32.dp))
            }
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = state.statusText,
                    style = MaterialTheme.typography.titleSmall,
                )
                Text(
                    text = "Language: ${state.languageTag}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }

        if (state.progressPercent != null) {
            Spacer(modifier = Modifier.height(12.dp))
            val fraction = (state.progressPercent.coerceIn(0, 100)) / 100f
            WavyProgress(fraction, Modifier.fillMaxWidth())
        }

        Spacer(modifier = Modifier.height(14.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
        ) {
            TextButton(
                onClick = onRetry,
                shapes = ButtonDefaults.shapes(),
            ) {
                Text(text = "Retry")
            }
            FilledTonalButton(
                onClick = onSwitchToTyping,
                shapes = ButtonDefaults.shapes(),
            ) {
                Text(text = "Type instead")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun LocalActionConfirmedCard(
    state: OverlayUiState.LocalActionConfirmed,
    onSendToAssistant: () -> Unit,
    onCancelAutoDismiss: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = onCancelAutoDismiss,
            )
            .padding(horizontal = 20.dp, vertical = 16.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(
                imageVector = if (state.isError) {
                    Icons.Rounded.ErrorOutline
                } else {
                    Icons.Rounded.Timer
                },
                contentDescription = null,
                tint = if (state.isError) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.primary
                },
            )
            Text(
                text = state.headline,
                style = MaterialTheme.typography.titleMedium,
                color = if (state.isError) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurface
                },
                modifier = Modifier.weight(1f),
            )
        }

        if (!state.detail.isNullOrBlank()) {
            Spacer(modifier = Modifier.height(6.dp))
            Text(
                text = state.detail,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }

        Spacer(modifier = Modifier.height(10.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.End,
        ) {
            TextButton(
                onClick = onSendToAssistant,
                shapes = ButtonDefaults.shapes(),
            ) {
                Text(text = "Send to Computer")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ErrorCard(
    state: OverlayUiState.Error,
    onRetry: () -> Unit,
    onReEnroll: () -> Unit,
    onSwitchToTyping: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 20.dp, vertical = 16.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.Rounded.ErrorOutline,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.error,
            )
            Spacer(modifier = Modifier.width(10.dp))
            Text(
                text = state.title,
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.weight(1f),
            )
        }
        Spacer(modifier = Modifier.height(6.dp))
        Text(
            text = state.detail,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(modifier = Modifier.height(14.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
        ) {
            if (!state.isRevoked) {
                FilledTonalButton(
                    onClick = onSwitchToTyping,
                    shapes = ButtonDefaults.shapes(),
                ) {
                    Text(text = "Type instead")
                }
                Button(
                    onClick = onRetry,
                    shapes = ButtonDefaults.shapes(),
                ) {
                    Text(text = if (state.cardTurnId == null) "Retry" else "Back to the card")
                }
            } else {
                Button(
                    onClick = onReEnroll,
                    shapes = ButtonDefaults.shapes(),
                ) {
                    Text(text = "Re-enroll")
                }
            }
        }
    }
}
