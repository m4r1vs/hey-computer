package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.card.CardHost
import io.github.m4r1vs.heycomputer.ui.components.LateLoadingIndicator
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.components.withAnswers
import io.github.m4r1vs.heycomputer.ui.composer.FACE_ABOVE
import io.github.m4r1vs.heycomputer.wire.StatusNote

@Composable
internal fun CompletedCard(
    state: OverlayUiState.Completed,
    cards: CardHost,
    answeredHere: List<StatusNote>,
    maxContentHeight: () -> Dp,
    onOpenInApp: (conversationId: Long?) -> Unit,
    onOpenLink: (url: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val isLoading = state.isLoadingDetails && state.answerMarkdown.isBlank()
    val hasAnswer = !isLoading && (state.answerMarkdown.isNotBlank() || state.errorDetail == null || state.widgets.isNotEmpty())
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = 16.dp, top = CARD_END, end = 16.dp, bottom = if (hasAnswer) CARD_END else FACE_ABOVE),
    ) {
        Text(
            text = state.promptText.ifBlank { "Answer" },
            // As in `StreamingCard`, from which it goes on.
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            // The way into the app for an answer without text.
            modifier = Modifier
                .fillMaxWidth()
                .clickable(onClickLabel = "Open in app") { onOpenInApp(state.conversationId) },
        )

        val steps = withAnswers(state.statusNotes, answeredHere)
        if (steps.isNotEmpty()) {
            Spacer(modifier = Modifier.height(6.dp))
            TurnSteps(notes = steps, maxListHeight = STEPS_HEIGHT)
        }

        if (state.errorDetail != null) {
            Spacer(modifier = Modifier.height(8.dp))
            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { onOpenInApp(state.conversationId) },
                shape = ShapeDefaults.Medium,
                color = MaterialTheme.colorScheme.errorContainer,
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ErrorOutline,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.size(18.dp),
                    )
                    Text(
                        text = state.errorDetail,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }

        when {
            isLoading -> {
                Spacer(modifier = Modifier.height(8.dp))
                Surface(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { onOpenInApp(state.conversationId) },
                    shape = ShapeDefaults.Large,
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 24.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        LateLoadingIndicator()
                    }
                }
            }

            hasAnswer -> {
                Spacer(modifier = Modifier.height(8.dp))
                AnswerContainer(
                    turnId = state.turnId,
                    markdown = state.answerMarkdown.ifEmpty {
                        if (state.widgets.isEmpty()) SharedCopy.shared.fail.empty else ""
                    },
                    widgets = state.widgets,
                    streaming = false,
                    cards = cards,
                    maxHeight = maxContentHeight,
                    onOpenLink = onOpenLink,
                    onClick = { onOpenInApp(state.conversationId) },
                    // Less than that with the keyboard open.
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
        }
    }
}
