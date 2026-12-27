package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.markdown.AssistantMarkdown
import io.github.m4r1vs.heycomputer.ui.components.SettledQuestions
import io.github.m4r1vs.heycomputer.ui.components.ThinkingWave
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.components.isSettledQuestion
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.wire.StatusNote
import io.github.m4r1vs.heycomputer.wire.StatusNoteKind

@Composable
internal fun StreamingCard(
    state: OverlayUiState.Streaming,
    maxContentHeight: Dp,
    onAnswerQuestion: (String) -> Unit,
    onOpenInApp: (conversationId: Long?) -> Unit,
    onOpenLink: (url: String) -> Unit,
    haptics: HapticsPlayer,
    modifier: Modifier = Modifier,
) {
    // Once there was an answer, a new "step" during the same question is why it failed: that is where the
    // controller puts it. It belongs into the card then, and not below it as well.
    var stepBefore by remember(state.pendingQuestion) { mutableStateOf<String?>(null) }
    val step = stepBefore ?: state.progressStatus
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
            step = step,
            isThinking = state.streamedMarkdown.isEmpty() && state.pendingQuestion == null && !state.isCancelling,
            haptics = haptics,
            // The card of a question is wider than the rest: it has large type and stands in another card.
            modifier = Modifier.padding(horizontal = SIDE - WIDER),
            waveInset = WIDER,
            question = state.pendingQuestion,
            isSubmitting = state.isSubmittingAnswer,
            error = state.progressStatus.takeIf { it != step },
            onAnswer = { answer ->
                stepBefore = step.orEmpty()
                onAnswerQuestion(answer)
            },
            onAnswered = { question, answer ->
                answeredHere += StatusNote(0L, StatusNoteKind.QUESTION, question, answer)
            },
        )

        Column(Modifier.padding(start = SIDE, end = SIDE, top = 6.dp)) {
            TurnSteps(
                notes = state.statusNotes.filterNot(StatusNote::isSettledQuestion),
                isRunning = true,
                current = step,
                maxListHeight = STEPS_HEIGHT,
            )
            SettledQuestions(state.statusNotes, answeredHere = answeredHere)
        }

        if (state.streamedMarkdown.isNotEmpty()) {
            Spacer(modifier = Modifier.height(10.dp))
            MarkdownContainer(
                markdown = state.streamedMarkdown,
                streaming = true,
                maxHeight = maxContentHeight,
                onOpenLink = onOpenLink,
                onClick = state.conversationId?.let { id -> { onOpenInApp(id) } },
                modifier = Modifier.weight(1f, fill = false).padding(horizontal = SIDE),
            )
        }
    }
}

@Composable
internal fun MarkdownContainer(
    markdown: String,
    streaming: Boolean,
    maxHeight: Dp,
    onOpenLink: (url: String) -> Unit,
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
) {
    val scrollState = rememberScrollState()
    Surface(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(max = maxHeight)
            .then(
                if (onClick != null) {
                    Modifier.clickable(onClick = onClick)
                } else {
                    Modifier
                },
            ),
        shape = ShapeDefaults.Large,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        AssistantMarkdown(
            markdown = markdown,
            streaming = streaming,
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(scrollState)
                .padding(14.dp),
            onLinkClick = onOpenLink,
        )
    }
}

/** The answer needs the rest of the card. */
internal val STEPS_HEIGHT = 200.dp

private val SIDE = 16.dp
private val WIDER = 8.dp
