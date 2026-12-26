package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.HelpOutline
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material3.ButtonGroup
import androidx.compose.material3.ButtonGroupDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState
import io.github.m4r1vs.heycomputer.markdown.AssistantMarkdown
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.ThinkingWave
import io.github.m4r1vs.heycomputer.ui.components.TurnSteps
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.wire.PendingQuestion
import io.github.m4r1vs.heycomputer.wire.QuestionKind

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
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
    ) {
        Text(
            text = state.promptText.ifBlank { "Working on it…" },
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth(),
        )

        Spacer(modifier = Modifier.height(8.dp))

        ThinkingWave(
            step = state.progressStatus,
            isThinking = state.streamedMarkdown.isEmpty() && state.pendingQuestion == null && !state.isCancelling,
            haptics = haptics,
        )

        Spacer(modifier = Modifier.height(4.dp))
        TurnSteps(
            notes = state.statusNotes,
            isRunning = true,
            current = state.progressStatus,
            maxListHeight = STEPS_HEIGHT,
        )

        if (state.streamedMarkdown.isNotEmpty()) {
            Spacer(modifier = Modifier.height(10.dp))
            MarkdownContainer(
                markdown = state.streamedMarkdown,
                streaming = true,
                maxHeight = maxContentHeight,
                onOpenLink = onOpenLink,
                onClick = state.conversationId?.let { id -> { onOpenInApp(id) } },
                modifier = Modifier.weight(1f, fill = false),
            )
        }

        if (state.pendingQuestion != null) {
            Spacer(modifier = Modifier.height(12.dp))
            PendingQuestionCard(
                question = state.pendingQuestion,
                isSubmitting = state.isSubmittingAnswer,
                onAnswer = onAnswerQuestion,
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

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun PendingQuestionCard(
    question: PendingQuestion,
    isSubmitting: Boolean,
    onAnswer: (String) -> Unit,
) {
    val words = SharedCopy.shared.turn
    var answerText by rememberSaveable(question.askedAtMs, question.question) { mutableStateOf("") }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.Large,
        color = MaterialTheme.colorScheme.tertiaryContainer,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
        ) {
            Row(
                verticalAlignment = Alignment.Top,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.HelpOutline,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onTertiaryContainer,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = question.question,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onTertiaryContainer,
                )
            }

            Spacer(modifier = Modifier.height(10.dp))

            when (question.kind) {
                QuestionKind.YES_NO -> {
                    ButtonGroup(
                        overflowIndicator = { menuState ->
                            ButtonGroupDefaults.OverflowIndicator(menuState = menuState)
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        clickableItem(
                            onClick = { onAnswer("yes") },
                            label = words.yes,
                            weight = 1f,
                            enabled = !isSubmitting,
                        )
                        clickableItem(
                            onClick = { onAnswer("no") },
                            label = words.no,
                            weight = 1f,
                            enabled = !isSubmitting,
                        )
                    }
                }

                QuestionKind.OPEN -> {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        TextField(
                            value = answerText,
                            onValueChange = { answerText = it },
                            modifier = Modifier.weight(1f),
                            enabled = !isSubmitting,
                            placeholder = { Text(words.answerHint) },
                            singleLine = true,
                            shape = ShapeDefaults.ExtraLarge,
                            colors = TextFieldDefaults.tonalColors().copy(
                                focusedIndicatorColor = Color.Transparent,
                                unfocusedIndicatorColor = Color.Transparent,
                                disabledIndicatorColor = Color.Transparent,
                            ),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                            keyboardActions = KeyboardActions(
                                onSend = {
                                    if (answerText.isNotBlank() && !isSubmitting) {
                                        onAnswer(answerText)
                                    }
                                },
                            ),
                        )
                        FilledIconButton(
                            onClick = {
                                if (answerText.isNotBlank()) {
                                    onAnswer(answerText)
                                }
                            },
                            enabled = answerText.isNotBlank() && !isSubmitting,
                            shapes = IconButtonDefaults.shapes(),
                        ) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.Send,
                                contentDescription = words.sendAnswer,
                            )
                        }
                    }
                }
            }
        }
    }
}

/** The answer needs the rest of the card. */
internal val STEPS_HEIGHT = 200.dp
