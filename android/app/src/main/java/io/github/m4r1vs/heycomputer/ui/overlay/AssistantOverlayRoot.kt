package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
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
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Timer
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.assistant.OverlayUiState

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun AssistantOverlayRoot(
    state: OverlayUiState,
    sessionEpoch: Long,
    onDismiss: () -> Unit,
    onTapToEdit: () -> Unit,
    onStopListening: () -> Unit,
    onDraftChanged: (String) -> Unit,
    onSubmitTyped: (String) -> Unit,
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
    onSendLocalPromptToAssistant: () -> Unit = {},
    onCancelAutoDismiss: () -> Unit = {},
) {
    val scrimColor by animateColorAsState(
        targetValue = Color.Black.copy(alpha = 0.32f),
        label = "assistantOverlayScrim",
    )
    val dismissInteractionSource = remember { MutableInteractionSource() }
    val density = LocalDensity.current
    val swipeUpThresholdPx = with(density) { 40.dp.toPx() }
    var followUpFocusTrigger by remember(sessionEpoch) { mutableIntStateOf(0) }

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(scrimColor)
            .clickable(
                interactionSource = dismissInteractionSource,
                indication = null,
                onClick = onDismiss,
            ),
    ) {
        val maxContentHeight = maxHeight * 0.62f

        Surface(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars))
                .padding(horizontal = 12.dp, vertical = 12.dp)
                // Consume taps inside the card so they do not bubble to the dismiss scrim.
                .pointerInput(Unit) {
                    detectTapGestures { }
                }
                // Swipe up on the overlay to open keyboard input.
                .pointerInput(state::class, sessionEpoch) {
                    var totalDragY = 0f
                    var triggered = false
                    detectVerticalDragGestures(
                        onDragStart = {
                            totalDragY = 0f
                            triggered = false
                        },
                        onDragEnd = {
                            totalDragY = 0f
                            triggered = false
                        },
                        onDragCancel = {
                            totalDragY = 0f
                            triggered = false
                        },
                        onVerticalDrag = { _, dragAmount ->
                            totalDragY += dragAmount
                            if (!triggered && totalDragY <= -swipeUpThresholdPx) {
                                triggered = true
                                when (state) {
                                    is OverlayUiState.Listening -> onTapToEdit()
                                    OverlayUiState.PermissionNeeded,
                                    is OverlayUiState.ModelDownloading,
                                    is OverlayUiState.Error,
                                    -> onSwitchToTyping()
                                    is OverlayUiState.Completed -> followUpFocusTrigger++
                                    else -> Unit
                                }
                            }
                        },
                    )
                },
            shape = ShapeDefaults.ExtraLarge,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            tonalElevation = 6.dp,
            shadowElevation = 12.dp,
        ) {
            Column(modifier = Modifier.fillMaxWidth()) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .size(width = 32.dp, height = 4.dp)
                            .clip(CircleShape)
                            .background(MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f)),
                    )
                }

                key(sessionEpoch) {
                    AnimatedContent(
                        targetState = state,
                        transitionSpec = { fadeIn() togetherWith fadeOut() },
                        contentKey = { it::class },
                        label = "assistantOverlayContent",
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

                            is OverlayUiState.Listening -> ListeningCard(
                                state = current,
                                onTapToEdit = onTapToEdit,
                                onStopListening = onStopListening,
                                onSwitchToTyping = onSwitchToTyping,
                            )

                            is OverlayUiState.Editing -> EditingCard(
                                state = current,
                                onDraftChanged = onDraftChanged,
                                onSubmit = onSubmitTyped,
                                onStartVoice = onStartVoiceFromEditing,
                            )

                            is OverlayUiState.Streaming -> StreamingCard(
                                state = current,
                                maxContentHeight = maxContentHeight,
                                onAnswerQuestion = onAnswerQuestion,
                                onCancelTurn = onCancelTurn,
                                onOpenInApp = onOpenInApp,
                                onOpenLink = onOpenLink,
                            )

                            is OverlayUiState.Completed -> CompletedCard(
                                state = current,
                                maxContentHeight = maxContentHeight,
                                followUpFocusTrigger = followUpFocusTrigger,
                                onSubmitFollowUp = onSubmitTyped,
                                onStartFollowUpVoice = onStartFollowUpVoice,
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
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun EditingCard(
    state: OverlayUiState.Editing,
    onDraftChanged: (String) -> Unit,
    onSubmit: (String) -> Unit,
    onStartVoice: () -> Unit,
) {
    val focusRequester = remember { FocusRequester() }

    LaunchedEffect(Unit) {
        focusRequester.requestFocus()
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
    ) {
        if (!state.infoBanner.isNullOrBlank()) {
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = ShapeDefaults.Medium,
                color = MaterialTheme.colorScheme.secondaryContainer,
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Info,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.size(18.dp),
                    )
                    Text(
                        text = state.infoBanner,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                    )
                }
            }
            Spacer(modifier = Modifier.height(10.dp))
        }

        TextField(
            value = state.draftText,
            onValueChange = onDraftChanged,
            modifier = Modifier
                .fillMaxWidth()
                .focusRequester(focusRequester),
            placeholder = {
                Text(
                    text = if (state.replyToTurnId != null) {
                        "Ask a follow-up…"
                    } else {
                        "Ask Hey Computer…"
                    },
                )
            },
            maxLines = 4,
            shape = ShapeDefaults.ExtraLarge,
            colors = TextFieldDefaults.tonalColors().copy(
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
                disabledIndicatorColor = Color.Transparent,
            ),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
            keyboardActions = KeyboardActions(
                onSend = {
                    if (state.draftText.isNotBlank()) {
                        onSubmit(state.draftText)
                    }
                },
            ),
        )

        Spacer(modifier = Modifier.height(10.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FilledTonalIconButton(
                onClick = onStartVoice,
                shapes = IconButtonDefaults.shapes(),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Mic,
                    contentDescription = "Use microphone",
                )
            }

            if (state.replyToTurnId != null) {
                Text(
                    text = "Follow-up",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }

            FilledIconButton(
                onClick = { onSubmit(state.draftText) },
                enabled = state.draftText.isNotBlank(),
                shapes = IconButtonDefaults.shapes(),
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.Send,
                    contentDescription = "Send",
                )
            }
        }
    }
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
            text = "Enroll this device with your Hey Computer server to use the voice assistant overlay.",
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
            LinearWavyProgressIndicator(
                progress = { fraction },
                modifier = Modifier.fillMaxWidth(),
            )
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
                Text(text = "Send to assistant")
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
                    Text(text = "Retry")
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
