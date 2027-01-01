package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.markdown.hasNoText
import io.github.m4r1vs.heycomputer.ui.card.AnswerContent
import io.github.m4r1vs.heycomputer.ui.card.CardHost
import io.github.m4r1vs.heycomputer.ui.card.LocalScrollBy
import io.github.m4r1vs.heycomputer.ui.components.ThinkingWave
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.components.WaveSwimmer
import io.github.m4r1vs.heycomputer.ui.components.withAnswers
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind
import io.github.m4r1vs.heycomputer.wire.WidgetSpec

@Composable
internal fun StreamingCard(
    state: OverlayUiState.Streaming,
    cards: CardHost,
    maxContentHeight: () -> Dp,
    /** The answer that was sent from the input bar. */
    writtenAnswer: String?,
    onAnswerQuestion: (String) -> Unit,
    onStop: () -> Unit,
    onOpenInApp: (conversationId: Long?) -> Unit,
    onOpenLink: (url: String) -> Unit,
    haptics: HapticsPlayer,
    swimmer: WaveSwimmer,
    modifier: Modifier = Modifier,
) {
    val answeredHere = remember(state.turnId) { mutableStateListOf<StatusNote>() }

    Column(modifier = modifier.fillMaxWidth().padding(vertical = 12.dp)) {
        Text(
            text = state.promptText.ifBlank { "Working on it…" },
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth().padding(horizontal = SIDE),
        )

        Spacer(modifier = Modifier.height(8.dp))

        ThinkingWave(
            step = state.progressStatus,
            isThinking = hasNoText(state.streamedMarkdown, isGrowing = true) && state.widgets.isEmpty() &&
                state.pendingQuestion == null && !state.isCancelling,
            haptics = haptics,
            // The card of a question is wider than the rest: it has large type and stands in another card.
            modifier = Modifier.padding(horizontal = SIDE - WIDER),
            waveInset = WIDER,
            question = state.pendingQuestion,
            isSubmitting = state.isSubmittingAnswer,
            error = state.lostAnswer?.problem,
            cleared = state.clearedQuestion,
            swimmer = swimmer,
            onAnswer = onAnswerQuestion,
            onStop = onStop,
            writtenAnswer = writtenAnswer,
            onAnswered = { question, answer ->
                answeredHere += StatusNote(0L, StatusNoteKind.QUESTION, question, answer)
            },
        )

        // All that it does during a question is to wait, which the card says.
        if (state.pendingQuestion == null) {
            TurnSteps(
                notes = withAnswers(state.statusNotes, answeredHere),
                modifier = Modifier.padding(start = SIDE, end = SIDE, top = 6.dp),
                isRunning = true,
                current = state.progressStatus,
                maxListHeight = STEPS_HEIGHT,
            )
        }

        if (!hasNoText(state.streamedMarkdown, isGrowing = true) || state.widgets.isNotEmpty()) {
            Spacer(modifier = Modifier.height(10.dp))
            AnswerContainer(
                turnId = state.turnId,
                markdown = state.streamedMarkdown,
                widgets = state.widgets,
                streaming = true,
                cards = cards,
                maxHeight = maxContentHeight,
                onOpenLink = onOpenLink,
                onClick = state.conversationId?.let { id -> { onOpenInApp(id) } },
                modifier = Modifier.weight(1f, fill = false).padding(horizontal = SIDE),
            )
        }
    }
}

/** An answer in a surface of its own, which scrolls. */
@Composable
internal fun AnswerContainer(
    turnId: Long?,
    markdown: String,
    widgets: List<WidgetSpec>,
    streaming: Boolean,
    cards: CardHost,
    /** Read while it is measured, which is after the input bar. */
    maxHeight: () -> Dp,
    onOpenLink: (url: String) -> Unit,
    modifier: Modifier = Modifier,
    /** With cards it is only for the text. Beside their buttons it would be too easy to touch. */
    onClick: (() -> Unit)? = null,
) {
    val scrollState = rememberScrollState()
    val whole = if (onClick != null && widgets.isEmpty()) Modifier.clickable(onClick = onClick) else Modifier
    Surface(
        modifier = modifier.fillMaxWidth().lowerThan(maxHeight).then(whole),
        shape = ShapeDefaults.Large,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        CompositionLocalProvider(LocalScrollBy provides { scrollState.dispatchRawDelta(it) }) {
            AnswerContent(
                turnId = turnId,
                markdown = markdown,
                widgets = widgets,
                streaming = streaming,
                host = cards,
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(scrollState)
                    .padding(14.dp),
                onLinkClick = onOpenLink,
                onTextClick = onClick.takeIf { widgets.isNotEmpty() },
                container = MaterialTheme.colorScheme.surfaceContainerHigh,
            )
        }
    }
}

/** The answer needs the rest of the card. */
internal val STEPS_HEIGHT = 200.dp

private val SIDE = 16.dp
private val WIDER = 8.dp

private fun Modifier.lowerThan(maxHeight: () -> Dp) = layout { measurable, constraints ->
    val max = maxHeight().roundToPx().coerceIn(constraints.minHeight, constraints.maxHeight)
    val placeable = measurable.measure(constraints.copy(maxHeight = max))
    layout(placeable.width, placeable.height) { placeable.place(0, 0) }
}
