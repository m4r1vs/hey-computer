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
import io.github.m4r1vs.heycomputer.ui.components.LateLoadingIndicator
import io.github.m4r1vs.heycomputer.ui.components.SettledQuestions
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.components.isSettledQuestion
import io.github.m4r1vs.heycomputer.ui.components.settledQuestions
import io.github.m4r1vs.heycomputer.wire.StatusNote

@Composable
internal fun CompletedCard(
    state: OverlayUiState.Completed,
    answeredHere: List<StatusNote>,
    maxContentHeight: Dp,
    onOpenInApp: (conversationId: Long?) -> Unit,
    onOpenLink: (url: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
    ) {
        Text(
            text = state.promptText.ifBlank { "Answer" },
            // As in `StreamingCard`, from which it goes on.
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth(),
        )

        val steps = state.statusNotes.filterNot(StatusNote::isSettledQuestion)
        if (steps.isNotEmpty()) {
            Spacer(modifier = Modifier.height(6.dp))
            TurnSteps(notes = steps, maxListHeight = STEPS_HEIGHT)
        }
        // They were already there while it ran, so they do not come in again.
        SettledQuestions(settledQuestions(state.statusNotes, answeredHere))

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
            state.isLoadingDetails && state.answerMarkdown.isBlank() -> {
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

            state.errorDetail != null && state.answerMarkdown.isBlank() -> Unit

            else -> {
                Spacer(modifier = Modifier.height(8.dp))
                MarkdownContainer(
                    markdown = state.answerMarkdown.ifEmpty { SharedCopy.shared.fail.empty },
                    streaming = false,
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
