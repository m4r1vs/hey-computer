package io.github.m4r1vs.heycomputer.wear.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.PhoneAndroid
import androidx.compose.material.icons.rounded.PriorityHigh
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.TransformingLazyColumn
import androidx.wear.compose.foundation.lazy.TransformingLazyColumnState
import androidx.wear.compose.foundation.lazy.rememberTransformingLazyColumnState
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.ButtonDefaults
import androidx.wear.compose.material3.ButtonGroup
import androidx.wear.compose.material3.Card
import androidx.wear.compose.material3.CardDefaults
import androidx.wear.compose.material3.EdgeButton
import androidx.wear.compose.material3.EdgeButtonSize
import androidx.wear.compose.material3.FilledIconButton
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.FilledTonalIconButton
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.IconButtonDefaults
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.OpenOnPhoneDialog
import androidx.wear.compose.material3.OpenOnPhoneDialogDefaults
import androidx.wear.compose.material3.ScreenScaffold
import androidx.wear.compose.material3.SurfaceTransformation
import androidx.wear.compose.material3.SwitchButton
import androidx.wear.compose.material3.Text
import androidx.wear.compose.material3.lazy.rememberTransformationSpec
import androidx.wear.compose.material3.lazy.transformedHeight
import androidx.wear.compose.material3.openOnPhoneDialogCurvedText
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.notify.failReasonTitle
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wear.R
import io.github.m4r1vs.heycomputer.wear.data.WearTurnSnapshot
import io.github.m4r1vs.heycomputer.wear.text.MarkdownDetector
import io.github.m4r1vs.heycomputer.wear.ui.components.WearComputerEyes
import io.github.m4r1vs.heycomputer.wear.ui.components.WearLoadingIndicator
import io.github.m4r1vs.heycomputer.wear.ui.components.WearQuestionMark
import io.github.m4r1vs.heycomputer.wear.ui.components.WearWave
import io.github.m4r1vs.heycomputer.wear.ui.theme.answer
import io.github.m4r1vs.heycomputer.wear.ui.theme.needsYou
import io.github.m4r1vs.heycomputer.wear.ui.theme.needsYouContainer
import io.github.m4r1vs.heycomputer.wear.ui.theme.onNeedsYou
import io.github.m4r1vs.heycomputer.wear.ui.theme.onNeedsYouContainer
import io.github.m4r1vs.heycomputer.wear.ui.theme.question
import io.github.m4r1vs.heycomputer.wear.ui.theme.wearSuccessColor
import io.github.m4r1vs.heycomputer.wire.QuestionKind
import kotlinx.coroutines.launch

@Composable
internal fun HomeScreen(
    connectionState: WsConnectionState,
    hasNotificationPermission: Boolean,
    onAskVoice: () -> Unit,
    onRequestNotifications: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val copy = SharedCopy.shared
    val listState = rememberTransformingLazyColumnState()
    val transformationSpec = rememberTransformationSpec()
    val mascotLook = when (connectionState) {
        is WsConnectionState.Connected -> null
        WsConnectionState.Connecting -> Offset(0.45f, -0.45f)
        WsConnectionState.Revoked, is WsConnectionState.Error -> Offset(0f, -0.5f)
        WsConnectionState.Disconnected -> Offset(-0.35f, 0.35f)
    }

    ScreenScaffold(scrollState = listState) { _ ->
        BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
            val pageHeight = maxHeight
            TransformingLazyColumn(
                state = listState,
                contentPadding = PaddingValues(
                    start = 16.dp,
                    end = 16.dp,
                    top = 0.dp,
                    bottom = 48.dp,
                ),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxSize().fadeAtEdges(listState),
            ) {
                item {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(pageHeight)
                            .padding(top = 24.dp, bottom = 16.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        WearComputerEyes(
                            size = 64.dp,
                            look = mascotLook,
                        )

                        if (connectionState !is WsConnectionState.Connected) {
                            ConnectionStatusPill(connectionState)
                        }

                        Button(
                            onClick = onAskVoice,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 58.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Mic,
                                contentDescription = null,
                                modifier = Modifier.size(22.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(
                                text = copy.ask.action,
                                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                                maxLines = 1,
                            )
                        }

                        if (!hasNotificationPermission) {
                            FilledTonalButton(
                                onClick = onRequestNotifications,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Notifications,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = "Allow notifications",
                                    style = MaterialTheme.typography.labelMedium,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }

                item {
                    FilledTonalButton(
                        onClick = onOpenSettings,
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Settings,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = "Setup",
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}

/**
 * The room of a page that does not scroll, between the time and the edge button. Without the padding of the
 * scaffold, which is for pages that scroll: with both, a line of text was all that fitted, and buttons had no height.
 */
private fun Modifier.stillPage(hasEdgeButton: Boolean): Modifier = fillMaxSize()
    .padding(start = 20.dp, end = 20.dp, top = 30.dp, bottom = if (hasEdgeButton) 58.dp else 22.dp)

/** A list goes dark towards an edge it scrolls past: the round screen would cut the ends of the line there. */
private fun Modifier.fadeAtEdges(list: TransformingLazyColumnState): Modifier = graphicsLayer {
    compositingStrategy = CompositingStrategy.Offscreen
}.drawWithContent {
    drawContent()
    val fade = EDGE_FADE.toPx()
    fun edge(at: Float, inwards: Float) = Brush.verticalGradient(
        0.74f to Color.Transparent,
        1f to Color.Black,
        startY = at,
        endY = at + inwards,
    )
    if (list.canScrollBackward) drawRect(edge(0f, fade), blendMode = BlendMode.DstIn)
    if (list.canScrollForward) drawRect(edge(size.height, -fade), blendMode = BlendMode.DstIn)
}

/** From here on a line of text is wider than the round screen. */
private val EDGE_FADE = 38.dp

@Composable
internal fun ListeningScreen(
    partialText: String,
    rmsDb: Float,
    onBeat: () -> Unit,
    onSendNow: () -> Unit,
    onCancel: () -> Unit,
) {
    val copy = SharedCopy.shared
    val pulse = ((rmsDb.coerceIn(-2f, 10f) + 2f) / 12f)
    val voiceScale = 0.90f + pulse * 0.32f
    val hasSpeech = partialText.isNotBlank()
    val motion = MaterialTheme.motionScheme

    ScreenScaffold { _ ->
        Column(
            modifier = Modifier.stillPage(hasEdgeButton = true),
            verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                modifier = Modifier.size(74.dp),
                contentAlignment = Alignment.Center,
            ) {
                WearLoadingIndicator(
                    size = 74.dp,
                    contained = false,
                    color = MaterialTheme.colorScheme.primary,
                    voiceScale = voiceScale,
                    onBeat = onBeat,
                )
                Icon(
                    imageVector = Icons.Rounded.Mic,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onPrimary,
                    modifier = Modifier.size(26.dp),
                )
            }

            AnimatedContent(
                targetState = if (hasSpeech) partialText else copy.composer.listening,
                transitionSpec = {
                    fadeIn(motion.defaultEffectsSpec()) togetherWith fadeOut(motion.fastEffectsSpec())
                },
                label = "listeningTranscript",
            ) { label ->
                Text(
                    text = label,
                    style = if (hasSpeech) {
                        MaterialTheme.typography.titleSmall
                    } else {
                        MaterialTheme.typography.bodyMedium
                    },
                    color = if (hasSpeech) {
                        MaterialTheme.colorScheme.onSurface
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    textAlign = TextAlign.Center,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        EdgeButton(
            onClick = if (hasSpeech) onSendNow else onCancel,
            modifier = Modifier.align(Alignment.BottomCenter),
            buttonSize = EdgeButtonSize.Small,
            colors = if (hasSpeech) {
                ButtonDefaults.buttonColors()
            } else {
                ButtonDefaults.filledTonalButtonColors()
            },
        ) {
            EdgeLabel(if (hasSpeech) copy.composer.send else copy.action.cancel)
        }
    }
}

@Composable
internal fun ActiveTurnScreen(
    snapshot: WearTurnSnapshot,
    onThinkingBeat: () -> Unit,
    onThinkingStepJump: () -> Unit,
    onCancelTurn: () -> Unit,
    onAnswerYesNo: (String) -> Unit,
    onAnswerByVoice: () -> Unit,
    onFollowUpVoice: () -> Unit,
    onOpenOnPhone: suspend () -> Result<Unit>,
    onNewAsk: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val copy = SharedCopy.shared
    val question = snapshot.pendingQuestion
    when {
        question != null -> QuestionScreen(
            questionText = question.question,
            kind = question.kind,
            onAnswerYesNo = onAnswerYesNo,
            onAnswerByVoice = onAnswerByVoice,
            onCancel = onCancelTurn,
        )

        snapshot.isStreaming -> StreamingScreen(
            snapshot = snapshot,
            onBeat = onThinkingBeat,
            onStepJump = onThinkingStepJump,
            onCancel = onCancelTurn,
        )

        snapshot.isCompleted -> {
            if (MarkdownDetector.requiresPhoneHandoff(snapshot.streamedText)) {
                MarkdownPhoneHandoffScreen(
                    promptText = snapshot.promptText,
                    onOpenOnPhone = onOpenOnPhone,
                    onNewAsk = onNewAsk,
                )
            } else {
                PlainAnswerScreen(
                    promptText = snapshot.promptText,
                    answerText = MarkdownDetector.prepareWatchPlainText(snapshot.streamedText),
                    onFollowUp = onFollowUpVoice,
                    onOpenOnPhone = onOpenOnPhone,
                    onNewAsk = onNewAsk,
                )
            }
        }

        else -> EndedTurnScreen(
            title = when {
                snapshot.isRevoked -> copy.status.revoked
                snapshot.isStopped -> copy.turn.cancelled
                else -> copy.turn.failed
            },
            detail = when {
                snapshot.isRevoked || snapshot.isStopped -> snapshot.errorMessage.orEmpty()
                else -> snapshot.errorMessage?.takeIf { it.isNotBlank() } ?: failReasonTitle(snapshot.failReason)
            },
            isFailure = !snapshot.isStopped,
            onPrimaryAction = if (snapshot.isRevoked) onOpenSettings else onNewAsk,
            primaryLabel = if (snapshot.isRevoked) "Setup" else copy.action.done,
        )
    }
}

/** The size comes from the button, which has little room at the edge. */
@Composable
private fun EdgeLabel(text: String) = Text(text, fontWeight = FontWeight.Bold, maxLines = 1)

/** What was asked. Not wider than a round watch is there. */
@Composable
private fun RequestPill(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .widthIn(max = 160.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerLow)
            .padding(horizontal = 10.dp, vertical = 4.dp),
    )
}

@Composable
private fun StreamingScreen(
    snapshot: WearTurnSnapshot,
    onBeat: () -> Unit,
    onStepJump: () -> Unit,
    onCancel: () -> Unit,
) {
    val copy = SharedCopy.shared
    val motion = MaterialTheme.motionScheme
    val statusText = snapshot.progressStatus?.takeIf { it.isNotBlank() }
        ?: snapshot.statusNotes.lastOrNull()?.text?.takeIf { it.isNotBlank() }
        ?: copy.turn.thinking
    val preview = snapshot.streamedText.trim().takeIf {
        it.isNotEmpty() && !MarkdownDetector.requiresPhoneHandoff(it)
    }?.let { MarkdownDetector.prepareWatchPlainText(it) }
    val stepKey = snapshot.progressStatus ?: snapshot.statusNotes.size

    ScreenScaffold { _ ->
        Column(
            modifier = Modifier.stillPage(hasEdgeButton = true),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (snapshot.promptText.isNotBlank()) {
                RequestPill(snapshot.promptText)
            }

            WearWave(
                step = stepKey,
                hasAnswer = preview != null,
                onBeat = onBeat,
                onStepJump = onStepJump,
                // The face looks over its edge.
                modifier = Modifier.padding(start = 4.dp, end = 4.dp, top = 16.dp),
            )

            AnimatedContent(
                targetState = preview ?: statusText,
                transitionSpec = {
                    (fadeIn(motion.defaultEffectsSpec()) + slideInVertically(motion.defaultSpatialSpec()) { it / 3 })
                        .togetherWith(
                            fadeOut(motion.fastEffectsSpec()) +
                                slideOutVertically(motion.fastSpatialSpec()) { -it / 3 },
                        )
                },
                label = "streamingStatusText",
            ) { displayText ->
                Text(
                    text = displayText,
                    style = if (preview != null) {
                        MaterialTheme.typography.answer
                    } else {
                        MaterialTheme.typography.titleSmall
                    },
                    color = MaterialTheme.colorScheme.onSurface,
                    textAlign = TextAlign.Center,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        EdgeButton(
            onClick = onCancel,
            modifier = Modifier.align(Alignment.BottomCenter),
            buttonSize = EdgeButtonSize.Small,
            colors = ButtonDefaults.filledTonalButtonColors(),
        ) {
            EdgeLabel(copy.composer.stop)
        }
    }
}

/** Yes is the answer that is easier to hit, as on the phone. */
private const val YES_WEIGHT = 1.8f

@Composable
private fun needsYouButtonColors() = ButtonDefaults.buttonColors(
    containerColor = needsYou,
    contentColor = onNeedsYou,
    iconColor = onNeedsYou,
)

@Composable
private fun QuestionScreen(
    questionText: String,
    kind: QuestionKind,
    onAnswerYesNo: (String) -> Unit,
    onAnswerByVoice: () -> Unit,
    onCancel: () -> Unit,
) {
    val copy = SharedCopy.shared
    val listState = rememberTransformingLazyColumnState()
    val transformationSpec = rememberTransformationSpec()

    ScreenScaffold(
        scrollState = listState,
        edgeButton = {
            EdgeButton(
                onClick = onCancel,
                buttonSize = EdgeButtonSize.Small,
                colors = ButtonDefaults.filledTonalButtonColors(),
            ) {
                EdgeLabel(copy.composer.stop)
            }
        },
    ) { contentPadding ->
        TransformingLazyColumn(
            state = listState,
            contentPadding = PaddingValues(
                start = 12.dp,
                end = 12.dp,
                // Right below the time: a short question and what it can be answered with fit in one look.
                top = contentPadding.calculateTopPadding(),
                bottom = contentPadding.calculateBottomPadding() + 12.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.fillMaxSize().fadeAtEdges(listState),
        ) {
            item {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally),
                ) {
                    WearQuestionMark(size = 20.dp)
                    Text(
                        text = copy.turn.needsInput,
                        style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Bold),
                        color = needsYou,
                    )
                }
            }
            item {
                Card(
                    modifier = Modifier
                        .fillMaxWidth()
                        .transformedHeight(this, transformationSpec),
                    colors = CardDefaults.cardColors(
                        containerColor = needsYouContainer,
                        contentColor = onNeedsYouContainer,
                    ),
                    transformation = SurfaceTransformation(transformationSpec),
                ) {
                    Text(
                        text = MarkdownDetector.prepareWatchPlainText(questionText),
                        style = MaterialTheme.typography.run { this.question },
                        color = onNeedsYouContainer,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
            if (kind == QuestionKind.YES_NO) {
                item {
                    val yesInteraction = remember { MutableInteractionSource() }
                    val noInteraction = remember { MutableInteractionSource() }
                    ButtonGroup(
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                        transformation = SurfaceTransformation(transformationSpec),
                    ) {
                        Button(
                            onClick = { onAnswerYesNo(copy.turn.yes) },
                            interactionSource = yesInteraction,
                            colors = needsYouButtonColors(),
                            modifier = Modifier
                                .weight(YES_WEIGHT)
                                .animateWidth(yesInteraction),
                        ) {
                            Text(
                                text = copy.turn.yes,
                                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                                textAlign = TextAlign.Center,
                                maxLines = 1,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        FilledTonalButton(
                            onClick = { onAnswerYesNo(copy.turn.no) },
                            interactionSource = noInteraction,
                            modifier = Modifier
                                .weight(1f)
                                .animateWidth(noInteraction),
                        ) {
                            Text(
                                text = copy.turn.no,
                                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                                textAlign = TextAlign.Center,
                                maxLines = 1,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
            } else {
                item {
                    Button(
                        onClick = onAnswerByVoice,
                        colors = needsYouButtonColors(),
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Mic,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = copy.action.reply,
                            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun MarkdownPhoneHandoffScreen(
    promptText: String,
    onOpenOnPhone: suspend () -> Result<Unit>,
    onNewAsk: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var showOpenedDialog by remember { mutableStateOf(false) }
    var handoffError by remember { mutableStateOf<String?>(null) }
    var isOpening by remember { mutableStateOf(false) }
    val openedText = stringResource(R.string.opened_on_phone)
    val unreachableText = stringResource(R.string.phone_unreachable)

    ScreenScaffold { _ ->
        Column(
            modifier = Modifier.stillPage(hasEdgeButton = true),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (promptText.isNotBlank()) {
                RequestPill(promptText)
            }

            Button(
                onClick = {
                    if (isOpening) return@Button
                    isOpening = true
                    handoffError = null
                    scope.launch {
                        val result = onOpenOnPhone()
                        isOpening = false
                        if (result.isSuccess) {
                            showOpenedDialog = true
                        } else {
                            handoffError = unreachableText
                        }
                    }
                },
                shape = RoundedCornerShape(28.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 64.dp),
            ) {
                if (isOpening) {
                    WearLoadingIndicator(
                        size = 28.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                } else {
                    Icon(
                        imageVector = Icons.Rounded.PhoneAndroid,
                        contentDescription = null,
                        modifier = Modifier.size(24.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        text = stringResource(R.string.open_on_phone),
                        style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                        maxLines = 2,
                    )
                }
            }

            if (handoffError != null) {
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.errorContainer)
                        .padding(horizontal = 10.dp, vertical = 4.dp),
                ) {
                    Text(
                        text = handoffError.orEmpty(),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        textAlign = TextAlign.Center,
                    )
                }
            } else {
                Text(
                    text = stringResource(R.string.rich_answer_hint),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                )
            }
        }

        EdgeButton(
            onClick = onNewAsk,
            modifier = Modifier.align(Alignment.BottomCenter),
            buttonSize = EdgeButtonSize.Small,
            colors = ButtonDefaults.filledTonalButtonColors(),
        ) {
            EdgeLabel(SharedCopy.shared.action.done)
        }
    }

    val curvedTextStyle = OpenOnPhoneDialogDefaults.curvedTextStyle
    OpenOnPhoneDialog(
        visible = showOpenedDialog,
        onDismissRequest = { showOpenedDialog = false },
        curvedText = { openOnPhoneDialogCurvedText(text = openedText, style = curvedTextStyle) },
    )
}

@Composable
private fun PlainAnswerScreen(
    promptText: String,
    answerText: String,
    onFollowUp: () -> Unit,
    onOpenOnPhone: suspend () -> Result<Unit>,
    onNewAsk: () -> Unit,
) {
    val listState = rememberTransformingLazyColumnState()
    val transformationSpec = rememberTransformationSpec()
    val scope = rememberCoroutineScope()
    var showOpenedDialog by remember { mutableStateOf(false) }
    var handoffError by remember { mutableStateOf<String?>(null) }
    val openedText = stringResource(R.string.opened_on_phone)
    val unreachableText = stringResource(R.string.phone_unreachable)

    ScreenScaffold(
        scrollState = listState,
        edgeButton = {
            EdgeButton(
                onClick = onFollowUp,
                buttonSize = EdgeButtonSize.Small,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Mic,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(Modifier.width(6.dp))
                EdgeLabel(SharedCopy.shared.action.reply)
            }
        },
    ) { contentPadding ->
        TransformingLazyColumn(
            state = listState,
            contentPadding = PaddingValues(
                start = 12.dp,
                end = 12.dp,
                top = contentPadding.calculateTopPadding(),
                bottom = contentPadding.calculateBottomPadding() + 12.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxSize().fadeAtEdges(listState),
        ) {
            if (promptText.isNotBlank()) {
                item {
                    Text(
                        text = promptText,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 28.dp),
                    )
                }
            }
            item {
                // On the page itself, as on the phone, and as far from the sides as the round edge needs it: nearer to
                // them the first and last letters of a line are gone long before the line is. It keeps its height at
                // the edges, where a surface shrinks: text that does not shrink with it loses its last line.
                Text(
                    text = answerText.ifBlank { SharedCopy.shared.turn.noOutput },
                    style = MaterialTheme.typography.answer,
                    color = MaterialTheme.colorScheme.onSurface,
                    textAlign = TextAlign.Start,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 22.dp),
                )
            }
            if (handoffError != null) {
                item {
                    Text(
                        text = handoffError.orEmpty(),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.error,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
            item {
                val phoneInteraction = remember { MutableInteractionSource() }
                val doneInteraction = remember { MutableInteractionSource() }
                ButtonGroup(
                    modifier = Modifier
                        .fillMaxWidth()
                        .transformedHeight(this, transformationSpec),
                    transformation = SurfaceTransformation(transformationSpec),
                ) {
                    FilledTonalIconButton(
                        onClick = {
                            handoffError = null
                            scope.launch {
                                val result = onOpenOnPhone()
                                if (result.isSuccess) {
                                    showOpenedDialog = true
                                } else {
                                    handoffError = unreachableText
                                }
                            }
                        },
                        shapes = IconButtonDefaults.animatedShapes(),
                        interactionSource = phoneInteraction,
                        modifier = Modifier
                            .weight(1f)
                            .animateWidth(phoneInteraction),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.PhoneAndroid,
                            contentDescription = stringResource(R.string.open_on_phone),
                        )
                    }
                    FilledTonalIconButton(
                        onClick = onNewAsk,
                        shapes = IconButtonDefaults.animatedShapes(),
                        interactionSource = doneInteraction,
                        modifier = Modifier
                            .weight(1f)
                            .animateWidth(doneInteraction),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Check,
                            contentDescription = SharedCopy.shared.action.done,
                        )
                    }
                }
            }
        }
    }

    val curvedTextStyle = OpenOnPhoneDialogDefaults.curvedTextStyle
    OpenOnPhoneDialog(
        visible = showOpenedDialog,
        onDismissRequest = { showOpenedDialog = false },
        curvedText = { openOnPhoneDialogCurvedText(text = openedText, style = curvedTextStyle) },
    )
}

@Composable
private fun EndedTurnScreen(
    title: String,
    detail: String,
    isFailure: Boolean,
    onPrimaryAction: () -> Unit,
    primaryLabel: String,
) {
    ScreenScaffold { _ ->
        Column(
            modifier = Modifier.stillPage(hasEdgeButton = true),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (isFailure) {
                Icon(
                    imageVector = Icons.Rounded.PriorityHigh,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.error,
                    modifier = Modifier.size(28.dp),
                )
            }
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                color = if (isFailure) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
                textAlign = TextAlign.Center,
            )
            if (detail.isNotBlank()) {
                Text(
                    text = detail,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        EdgeButton(
            onClick = onPrimaryAction,
            modifier = Modifier.align(Alignment.BottomCenter),
            buttonSize = EdgeButtonSize.Small,
        ) {
            EdgeLabel(primaryLabel)
        }
    }
}

@Composable
internal fun ConfirmPairingScreen(
    dashboardUrl: String,
    isEnrolling: Boolean,
    errorMessage: String?,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
) {
    val host = remember(dashboardUrl) { UrlNormalizer.serverName(dashboardUrl) }

    ScreenScaffold { _ ->
        Column(
            modifier = Modifier.stillPage(hasEdgeButton = !errorMessage.isNullOrBlank()),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            WearComputerEyes(
                size = 42.dp,
                look = Offset(0f, 0.35f),
            )
            Text(
                text = "Enroll watch?",
                style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                color = MaterialTheme.colorScheme.primary,
                textAlign = TextAlign.Center,
            )
            // What went wrong needs the room.
            if (errorMessage.isNullOrBlank()) {
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(14.dp))
                        .background(MaterialTheme.colorScheme.surfaceContainer)
                        .padding(horizontal = 10.dp, vertical = 4.dp),
                ) {
                    Text(
                        text = host,
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                        textAlign = TextAlign.Center,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (isEnrolling) {
                WearLoadingIndicator(size = 40.dp)
            } else if (!errorMessage.isNullOrBlank()) {
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.errorContainer)
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                ) {
                    Text(
                        text = errorMessage,
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onErrorContainer,
                        textAlign = TextAlign.Center,
                        maxLines = 3,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            } else {
                val cancelInteraction = remember { MutableInteractionSource() }
                val confirmInteraction = remember { MutableInteractionSource() }
                ButtonGroup(modifier = Modifier.fillMaxWidth(0.86f)) {
                    FilledTonalIconButton(
                        onClick = onCancel,
                        shapes = IconButtonDefaults.animatedShapes(),
                        interactionSource = cancelInteraction,
                        modifier = Modifier
                            .weight(1f)
                            .animateWidth(cancelInteraction),
                    ) {
                        Icon(Icons.Rounded.Close, contentDescription = SharedCopy.shared.action.cancel)
                    }
                    FilledIconButton(
                        onClick = onConfirm,
                        shapes = IconButtonDefaults.animatedShapes(),
                        interactionSource = confirmInteraction,
                        modifier = Modifier
                            .weight(1f)
                            .animateWidth(confirmInteraction),
                    ) {
                        Icon(Icons.Rounded.Check, contentDescription = "Enroll")
                    }
                }
            }
        }

        if (!errorMessage.isNullOrBlank() && !isEnrolling) {
            EdgeButton(
                onClick = onCancel,
                modifier = Modifier.align(Alignment.BottomCenter),
                buttonSize = EdgeButtonSize.Small,
                colors = ButtonDefaults.filledTonalButtonColors(),
            ) {
                EdgeLabel(SharedCopy.shared.action.close)
            }
        }
    }
}

@Composable
internal fun SetupScreen(
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    backgroundConnectionEnabled: Boolean,
    matchPhoneTheme: Boolean,
    hasSyncedPhoneTheme: Boolean,
    hasNotificationPermission: Boolean,
    onEnroll: suspend (dashboardUrl: String, token: String) -> Result<Unit>,
    onPairViaPhone: suspend () -> Result<Unit>,
    onToggleBackgroundConnection: (Boolean) -> Unit,
    onToggleMatchPhoneTheme: (Boolean) -> Unit,
    onRequestNotifications: () -> Unit,
    onUnenroll: () -> Unit,
    onDone: () -> Unit,
) {
    val listState = rememberTransformingLazyColumnState()
    val transformationSpec = rememberTransformationSpec()
    val scope = rememberCoroutineScope()
    var dashboardUrl by rememberSaveable { mutableStateOf(enrollmentState.dashboardBaseUrl) }
    var token by rememberSaveable { mutableStateOf("") }
    var showManualEntry by rememberSaveable { mutableStateOf(false) }
    var isOpeningPhone by remember { mutableStateOf(false) }
    var phonePairStatus by remember { mutableStateOf<String?>(null) }
    var isEnrolling by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }

    val setupContent: @Composable (PaddingValues) -> Unit = { contentPadding ->
        TransformingLazyColumn(
            state = listState,
            contentPadding = PaddingValues(
                start = 12.dp,
                end = 12.dp,
                top = contentPadding.calculateTopPadding() + 24.dp,
                bottom = contentPadding.calculateBottomPadding() + 18.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxSize().fadeAtEdges(listState),
        ) {
            item {
                ListHeader(
                    transformation = SurfaceTransformation(transformationSpec),
                    modifier = Modifier.transformedHeight(this, transformationSpec),
                ) {
                    Text(
                        text = SharedCopy.shared.brand.app,
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold),
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
            }

            if (enrollmentState.isEnrolled) {
                item {
                    Card(
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                        shape = RoundedCornerShape(20.dp),
                        colors = CardDefaults.cardColors(
                            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                            contentColor = MaterialTheme.colorScheme.onSurface,
                        ),
                        transformation = SurfaceTransformation(transformationSpec),
                    ) {
                        Column(
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            ConnectionStatusPill(connectionState)
                            Text(
                                text = UrlNormalizer.serverName(enrollmentState.apiBaseUrl),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurface,
                                textAlign = TextAlign.Center,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (enrollmentState.deviceName.isNotBlank()) {
                                Text(
                                    text = enrollmentState.deviceName,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
                item {
                    SwitchButton(
                        checked = backgroundConnectionEnabled,
                        onCheckedChange = onToggleBackgroundConnection,
                        label = { Text("Live background") },
                        secondaryLabel = { Text("Notifications while idle") },
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                    )
                }
                item {
                    SwitchButton(
                        checked = matchPhoneTheme,
                        onCheckedChange = onToggleMatchPhoneTheme,
                        label = { Text("Match phone colors") },
                        secondaryLabel = {
                            Text(
                                when {
                                    !matchPhoneTheme -> "Using watch colors"
                                    hasSyncedPhoneTheme -> "Synced from phone"
                                    else -> "Open phone app to sync"
                                },
                            )
                        },
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                    )
                }
                if (!hasNotificationPermission) {
                    item {
                        FilledTonalButton(
                            onClick = onRequestNotifications,
                            transformation = SurfaceTransformation(transformationSpec),
                            modifier = Modifier
                                .fillMaxWidth()
                                .transformedHeight(this, transformationSpec),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Notifications,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(6.dp))
                            Text("Allow notifications")
                        }
                    }
                }
                item {
                    FilledTonalButton(
                        onClick = onUnenroll,
                        colors = ButtonDefaults.filledTonalButtonColors(
                            containerColor = MaterialTheme.colorScheme.errorContainer,
                            contentColor = MaterialTheme.colorScheme.onErrorContainer,
                        ),
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                    ) {
                        Text("Unenroll")
                    }
                }
            } else {
                if (enrollmentState.revoked) {
                    item {
                        Card(
                            modifier = Modifier
                                .fillMaxWidth()
                                .transformedHeight(this, transformationSpec),
                            shape = RoundedCornerShape(18.dp),
                            colors = CardDefaults.cardColors(
                                containerColor = MaterialTheme.colorScheme.errorContainer,
                                contentColor = MaterialTheme.colorScheme.onErrorContainer,
                            ),
                            transformation = SurfaceTransformation(transformationSpec),
                        ) {
                            Text(
                                text = "Device revoked. Enroll again.",
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onErrorContainer,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
                item {
                    Button(
                        enabled = !isOpeningPhone,
                        onClick = {
                            isOpeningPhone = true
                            phonePairStatus = null
                            scope.launch {
                                val result = onPairViaPhone()
                                isOpeningPhone = false
                                phonePairStatus = if (result.isSuccess) {
                                    "Scan QR code on phone…"
                                } else {
                                    "Phone unreachable — open Setup → Pair Watch on phone"
                                }
                            }
                        },
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 54.dp)
                            .transformedHeight(this, transformationSpec),
                    ) {
                        if (isOpeningPhone) {
                            WearLoadingIndicator(
                                size = 24.dp,
                                color = MaterialTheme.colorScheme.onPrimary,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Rounded.PhoneAndroid,
                                contentDescription = null,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(
                                text = "Pair via phone",
                                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                            )
                        }
                    }
                }
                if (!phonePairStatus.isNullOrBlank()) {
                    item {
                        Text(
                            text = phonePairStatus.orEmpty(),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
                item {
                    FilledTonalButton(
                        onClick = { showManualEntry = !showManualEntry },
                        transformation = SurfaceTransformation(transformationSpec),
                        modifier = Modifier
                            .fillMaxWidth()
                            .transformedHeight(this, transformationSpec),
                    ) {
                        Text(if (showManualEntry) "Hide manual" else "Enter manually")
                    }
                }
                if (showManualEntry) {
                    item {
                        WearTextFieldCard(
                            label = "Server URL",
                            value = dashboardUrl,
                            placeholder = "https://hc.example.com",
                            onValueChange = { dashboardUrl = it },
                            modifier = Modifier.transformedHeight(this, transformationSpec),
                        )
                    }
                    item {
                        WearTextFieldCard(
                            label = "Token",
                            value = token,
                            placeholder = "Enrollment token",
                            onValueChange = { token = it },
                            modifier = Modifier.transformedHeight(this, transformationSpec),
                        )
                    }
                    if (!errorMessage.isNullOrBlank()) {
                        item {
                            Text(
                                text = errorMessage.orEmpty(),
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.error,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                    item {
                        Button(
                            enabled = !isEnrolling && dashboardUrl.isNotBlank() && token.isNotBlank(),
                            onClick = {
                                isEnrolling = true
                                errorMessage = null
                                scope.launch {
                                    val result = onEnroll(dashboardUrl, token)
                                    isEnrolling = false
                                    result.onSuccess {
                                        token = ""
                                        onDone()
                                    }.onFailure { err ->
                                        errorMessage = err.message ?: "Enrollment failed"
                                    }
                                }
                            },
                            transformation = SurfaceTransformation(transformationSpec),
                            modifier = Modifier
                                .fillMaxWidth()
                                .transformedHeight(this, transformationSpec),
                        ) {
                            if (isEnrolling) {
                                WearLoadingIndicator(
                                    size = 24.dp,
                                    color = MaterialTheme.colorScheme.onPrimary,
                                )
                            } else {
                                Text(
                                    text = "Enroll",
                                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    if (enrollmentState.isEnrolled) {
        ScreenScaffold(
            scrollState = listState,
            edgeButton = {
                EdgeButton(
                    onClick = onDone,
                    buttonSize = EdgeButtonSize.Small,
                ) {
                    EdgeLabel(SharedCopy.shared.action.back)
                }
            },
            content = { contentPadding -> setupContent(contentPadding) },
        )
    } else {
        ScreenScaffold(
            scrollState = listState,
            content = { contentPadding -> setupContent(contentPadding) },
        )
    }
}

@Composable
private fun WearTextFieldCard(
    label: String,
    value: String,
    placeholder: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .border(1.dp, MaterialTheme.colorScheme.outline, RoundedCornerShape(16.dp))
            .padding(horizontal = 12.dp, vertical = 8.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(2.dp))
        Box {
            if (value.isEmpty()) {
                Text(
                    text = placeholder,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f),
                )
            }
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                singleLine = true,
                textStyle = TextStyle(
                    color = MaterialTheme.colorScheme.onSurface,
                    fontSize = MaterialTheme.typography.bodySmall.fontSize,
                ),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun ConnectionStatusPill(state: WsConnectionState) {
    val copy = SharedCopy.shared.status
    val (dotColor, label) = when (state) {
        is WsConnectionState.Connected -> wearSuccessColor to copy.connected
        WsConnectionState.Connecting -> MaterialTheme.colorScheme.primary to copy.connecting
        WsConnectionState.Revoked -> MaterialTheme.colorScheme.error to copy.revoked
        is WsConnectionState.Error -> MaterialTheme.colorScheme.error to copy.error
        WsConnectionState.Disconnected -> MaterialTheme.colorScheme.onSurfaceVariant to copy.offline
    }
    Row(
        modifier = Modifier
            .clip(CircleShape)
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .padding(horizontal = 10.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            modifier = Modifier
                .size(7.dp)
                .clip(CircleShape)
                .background(dotColor),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
        )
    }
}
