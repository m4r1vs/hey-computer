package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun CompletedCard(
    state: OverlayUiState.Completed,
    maxContentHeight: Dp,
    followUpFocusTrigger: Int,
    onSubmitFollowUp: (String) -> Unit,
    onStartFollowUpVoice: (turnId: Long, conversationId: Long?) -> Unit,
    onOpenInApp: (conversationId: Long?) -> Unit,
    onOpenLink: (url: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var followUpText by rememberSaveable(state.turnId) { mutableStateOf("") }
    val focusRequester = remember { FocusRequester() }
    val keyboardController = LocalSoftwareKeyboardController.current

    LaunchedEffect(followUpFocusTrigger) {
        if (followUpFocusTrigger > 0) {
            focusRequester.requestFocus()
            keyboardController?.show()
        }
    }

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
            CollapsibleStatusNotes(notes = state.statusNotes)
        }

        Spacer(modifier = Modifier.height(8.dp))

        MarkdownContainer(
            markdown = state.answerMarkdown.ifEmpty { "(Empty response)" },
            streaming = false,
            maxHeight = maxContentHeight,
            onOpenLink = onOpenLink,
            onClick = { onOpenInApp(state.conversationId) },
        )

        Spacer(modifier = Modifier.height(10.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            TextField(
                value = followUpText,
                onValueChange = { followUpText = it },
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(focusRequester),
                placeholder = { Text("Ask a follow-up…") },
                maxLines = 3,
                shape = ShapeDefaults.ExtraLarge,
                colors = TextFieldDefaults.tonalColors().copy(
                    focusedIndicatorColor = Color.Transparent,
                    unfocusedIndicatorColor = Color.Transparent,
                    disabledIndicatorColor = Color.Transparent,
                ),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(
                    onSend = {
                        if (followUpText.isNotBlank()) {
                            onSubmitFollowUp(followUpText)
                        }
                    },
                ),
            )

            FilledTonalIconButton(
                onClick = { onStartFollowUpVoice(state.turnId, state.conversationId) },
                shapes = IconButtonDefaults.shapes(),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Mic,
                    contentDescription = "Voice follow-up",
                )
            }

            FilledIconButton(
                onClick = {
                    if (followUpText.isNotBlank()) {
                        onSubmitFollowUp(followUpText)
                    }
                },
                enabled = followUpText.isNotBlank(),
                shapes = IconButtonDefaults.shapes(),
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.Send,
                    contentDescription = "Send follow-up",
                )
            }
        }
    }
}
