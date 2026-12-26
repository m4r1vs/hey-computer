package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps

@Composable
internal fun CompletedCard(
    state: OverlayUiState.Completed,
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
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth(),
        )

        if (state.statusNotes.isNotEmpty()) {
            Spacer(modifier = Modifier.height(6.dp))
            TurnSteps(notes = state.statusNotes, maxListHeight = STEPS_HEIGHT)
        }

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
