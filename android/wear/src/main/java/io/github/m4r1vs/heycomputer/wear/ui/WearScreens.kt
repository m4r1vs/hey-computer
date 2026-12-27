package io.github.m4r1vs.heycomputer.wear.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.PhoneAndroid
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.wear.compose.foundation.lazy.TransformingLazyColumn
import androidx.wear.compose.foundation.lazy.rememberTransformingLazyColumnState
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.ButtonDefaults
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.EdgeButton
import androidx.wear.compose.material3.FilledTonalButton
import androidx.wear.compose.material3.Icon
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.ScreenScaffold
import androidx.wear.compose.material3.SwitchButton
import androidx.wear.compose.material3.Text
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.notify.failReasonTitle
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.wear.R
import io.github.m4r1vs.heycomputer.wear.data.WearTurnSnapshot
import io.github.m4r1vs.heycomputer.wear.text.MarkdownDetector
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
    ScreenScaffold { contentPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(contentPadding)
                .padding(start = 18.dp, end = 18.dp, bottom = 48.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            ConnectionStatusRow(connectionState)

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
                    style = MaterialTheme.typography.titleSmall,
                )
            }

            if (!hasNotificationPermission) {
                FilledTonalButton(
                    onClick = onRequestNotifications,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = "Allow notifications",
                        style = MaterialTheme.typography.labelMedium,
                    )
                }
            }
        }

        EdgeButton(
            onClick = onOpenSettings,
            modifier = Modifier.align(Alignment.BottomCenter),
            colors = ButtonDefaults.filledTonalButtonColors(),
        ) {
            Icon(
                imageVector = Icons.Rounded.Settings,
                contentDescription = "Settings",
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
internal fun ListeningScreen(
    partialText: String,
    rmsDb: Float,
    isFollowUp: Boolean,
    onSendNow: () -> Unit,
    onCancel: () -> Unit,
) {
    val pulseScale = ((rmsDb.coerceIn(-2f, 10f) + 2f) / 12f)
    val ringSize = 44.dp + (12.dp * pulseScale)

    ScreenScaffold { contentPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(contentPadding)
                .padding(start = 18.dp, end = 18.dp, bottom = 52.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                modifier = Modifier
                    .size(ringSize)
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.22f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Mic,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(24.dp),
                )
            }

            Text(
                text = if (partialText.isNotBlank()) {
                    partialText
                } else if (isFollowUp) {
                    "Listening for reply…"
                } else {
                    "Listening…"
                },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onBackground,
                textAlign = TextAlign.Center,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
        }

        EdgeButton(
            onClick = if (partialText.isNotBlank()) onSendNow else onCancel,
            modifier = Modifier.align(Alignment.BottomCenter),
            colors = if (partialText.isNotBlank()) {
                ButtonDefaults.buttonColors()
            } else {
                ButtonDefaults.filledTonalButtonColors()
            },
        ) {
            Text(if (partialText.isNotBlank()) "Send" else "Cancel")
        }
    }
}

@Composable
internal fun ActiveTurnScreen(
    snapshot: WearTurnSnapshot,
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

        else -> ErrorTurnScreen(
            title = if (snapshot.isRevoked) {
                copy.status.revoked
            } else {
                failReasonTitle(snapshot.failReason)
            },
            detail = snapshot.errorMessage.orEmpty(),
            isRevoked = snapshot.isRevoked,
            onPrimaryAction = if (snapshot.isRevoked) onOpenSettings else onNewAsk,
            primaryLabel = if (snapshot.isRevoked) "Setup" else "Done",
        )
    }
}

@Composable
private fun StreamingScreen(
    snapshot: WearTurnSnapshot,
    onCancel: () -> Unit,
) {
    val copy = SharedCopy.shared
    val statusText = snapshot.progressStatus?.takeIf { it.isNotBlank() }
        ?: snapshot.statusNotes.lastOrNull()?.text?.takeIf { it.isNotBlank() }
        ?: copy.turn.thinking
    val preview = snapshot.streamedText.trim().takeIf {
        it.isNotEmpty() && !MarkdownDetector.requiresPhoneHandoff(it)
    }?.let { MarkdownDetector.prepareWatchPlainText(it) }

    ScreenScaffold { contentPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(contentPadding)
                .padding(start = 18.dp, end = 18.dp, bottom = 52.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            CircularProgressIndicator(modifier = Modifier.size(28.dp))
            Text(
                text = preview ?: statusText,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onBackground,
                textAlign = TextAlign.Center,
                maxLines = 4,
                overflow = TextOverflow.Ellipsis,
            )
            if (snapshot.promptText.isNotBlank()) {
                Text(
                    text = snapshot.promptText,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        EdgeButton(
            onClick = onCancel,
            modifier = Modifier.align(Alignment.BottomCenter),
            colors = ButtonDefaults.filledTonalButtonColors(),
        ) {
            Text("Cancel")
        }
    }
}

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

    ScreenScaffold(scrollState = listState) { contentPadding ->
        TransformingLazyColumn(
            state = listState,
            contentPadding = PaddingValues(
                start = 14.dp,
                end = 14.dp,
                top = contentPadding.calculateTopPadding() + 26.dp,
                bottom = 36.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
            item {
                Text(
                    text = copy.turn.needsInput,
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            item {
                Text(
                    text = MarkdownDetector.prepareWatchPlainText(questionText),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onBackground,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (kind == QuestionKind.YES_NO) {
                item {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Button(
                            onClick = { onAnswerYesNo(copy.turn.yes) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(copy.turn.yes)
                        }
                        FilledTonalButton(
                            onClick = { onAnswerYesNo(copy.turn.no) },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(copy.turn.no)
                        }
                    }
                }
            } else {
                item {
                    Button(
                        onClick = onAnswerByVoice,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Mic,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text("Reply")
                    }
                }
            }
            item {
                FilledTonalButton(
                    onClick = onCancel,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text("Cancel")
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
    var handoffStatus by remember { mutableStateOf<String?>(null) }
    var isOpening by remember { mutableStateOf(false) }
    val openedText = stringResource(R.string.opened_on_phone)
    val unreachableText = stringResource(R.string.phone_unreachable)

    ScreenScaffold { contentPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(contentPadding)
                .padding(start = 16.dp, end = 16.dp, bottom = 50.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (promptText.isNotBlank()) {
                Text(
                    text = promptText,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Button(
                onClick = {
                    if (isOpening) return@Button
                    isOpening = true
                    scope.launch {
                        val result = onOpenOnPhone()
                        isOpening = false
                        handoffStatus = if (result.isSuccess) openedText else unreachableText
                    }
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 72.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.PhoneAndroid,
                    contentDescription = null,
                    modifier = Modifier.size(24.dp),
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    text = stringResource(R.string.open_on_phone),
                    style = MaterialTheme.typography.titleMedium,
                )
            }

            Text(
                text = handoffStatus ?: stringResource(R.string.rich_answer_hint),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        }

        EdgeButton(
            onClick = onNewAsk,
            modifier = Modifier.align(Alignment.BottomCenter),
            colors = ButtonDefaults.filledTonalButtonColors(),
        ) {
            Text("New")
        }
    }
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
    val scope = rememberCoroutineScope()
    var handoffStatus by remember { mutableStateOf<String?>(null) }
    val openedText = stringResource(R.string.opened_on_phone)
    val unreachableText = stringResource(R.string.phone_unreachable)

    ScreenScaffold(scrollState = listState) { contentPadding ->
        TransformingLazyColumn(
            state = listState,
            contentPadding = PaddingValues(
                start = 16.dp,
                end = 16.dp,
                top = contentPadding.calculateTopPadding() + 26.dp,
                bottom = 44.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxSize(),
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
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
            item {
                Text(
                    text = answerText.ifBlank { SharedCopy.shared.turn.noOutput },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onBackground,
                    textAlign = TextAlign.Start,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            item {
                Button(
                    onClick = onFollowUp,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Mic,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text("Follow up")
                }
            }
            item {
                FilledTonalButton(
                    onClick = {
                        scope.launch {
                            val result = onOpenOnPhone()
                            handoffStatus = if (result.isSuccess) openedText else unreachableText
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(handoffStatus ?: stringResource(R.string.open_on_phone))
                }
            }
            item {
                FilledTonalButton(
                    onClick = onNewAsk,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text("Done")
                }
            }
        }
    }
}

@Composable
private fun ErrorTurnScreen(
    title: String,
    detail: String,
    isRevoked: Boolean,
    onPrimaryAction: () -> Unit,
    primaryLabel: String,
) {
    ScreenScaffold { contentPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(contentPadding)
                .padding(start = 18.dp, end = 18.dp, bottom = 52.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                color = if (isRevoked) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary,
                textAlign = TextAlign.Center,
            )
            if (detail.isNotBlank()) {
                Text(
                    text = detail,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    maxLines = 4,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        EdgeButton(
            onClick = onPrimaryAction,
            modifier = Modifier.align(Alignment.BottomCenter),
        ) {
            Text(primaryLabel)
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

    ScreenScaffold { contentPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(contentPadding)
                .padding(start = 16.dp, end = 16.dp, bottom = 50.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterVertically),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text = "Enroll watch?",
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.primary,
                textAlign = TextAlign.Center,
            )
            Text(
                text = host,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onBackground,
                textAlign = TextAlign.Center,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (isEnrolling) {
                CircularProgressIndicator(modifier = Modifier.size(24.dp))
            } else if (!errorMessage.isNullOrBlank()) {
                Text(
                    text = errorMessage,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.error,
                    textAlign = TextAlign.Center,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    FilledTonalButton(onClick = onCancel) {
                        Icon(Icons.Rounded.Close, contentDescription = "Cancel")
                    }
                    Button(onClick = onConfirm) {
                        Icon(Icons.Rounded.Check, contentDescription = "Enroll")
                    }
                }
            }
        }

        if (!errorMessage.isNullOrBlank() && !isEnrolling) {
            EdgeButton(
                onClick = onCancel,
                modifier = Modifier.align(Alignment.BottomCenter),
                colors = ButtonDefaults.filledTonalButtonColors(),
            ) {
                Text("Close")
            }
        }
    }
}

@Composable
internal fun SetupScreen(
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    backgroundConnectionEnabled: Boolean,
    hasNotificationPermission: Boolean,
    onEnroll: suspend (dashboardUrl: String, token: String) -> Result<Unit>,
    onPairViaPhone: suspend () -> Result<Unit>,
    onToggleBackgroundConnection: (Boolean) -> Unit,
    onRequestNotifications: () -> Unit,
    onUnenroll: () -> Unit,
    onDone: () -> Unit,
) {
    val listState = rememberTransformingLazyColumnState()
    val scope = rememberCoroutineScope()
    var dashboardUrl by rememberSaveable { mutableStateOf(enrollmentState.dashboardBaseUrl) }
    var token by rememberSaveable { mutableStateOf("") }
    var showManualEntry by rememberSaveable { mutableStateOf(false) }
    var isOpeningPhone by remember { mutableStateOf(false) }
    var phonePairStatus by remember { mutableStateOf<String?>(null) }
    var isEnrolling by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }

    ScreenScaffold(scrollState = listState) { contentPadding ->
        TransformingLazyColumn(
            state = listState,
            contentPadding = PaddingValues(
                start = 16.dp,
                end = 16.dp,
                top = contentPadding.calculateTopPadding() + 26.dp,
                bottom = 44.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxSize(),
        ) {
            item {
                Text(
                    text = SharedCopy.shared.brand.app,
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.primary,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            if (enrollmentState.isEnrolled) {
                item {
                    Column(
                        horizontalAlignment = Alignment.CenterHorizontally,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        ConnectionStatusRow(connectionState)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            text = UrlNormalizer.serverName(enrollmentState.apiBaseUrl),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                        )
                        if (enrollmentState.deviceName.isNotBlank()) {
                            Text(
                                text = enrollmentState.deviceName,
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                item {
                    SwitchButton(
                        checked = backgroundConnectionEnabled,
                        onCheckedChange = onToggleBackgroundConnection,
                        label = { Text("Live background") },
                        secondaryLabel = { Text("Notifications while idle") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (!hasNotificationPermission) {
                    item {
                        FilledTonalButton(
                            onClick = onRequestNotifications,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("Allow notifications")
                        }
                    }
                }
                item {
                    Button(
                        onClick = onDone,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Back")
                    }
                }
                item {
                    FilledTonalButton(
                        onClick = onUnenroll,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text("Unenroll")
                    }
                }
            } else {
                if (enrollmentState.revoked) {
                    item {
                        Text(
                            text = "Device revoked. Enroll again.",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.error,
                            textAlign = TextAlign.Center,
                            modifier = Modifier.fillMaxWidth(),
                        )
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
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 54.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.PhoneAndroid,
                            contentDescription = null,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text("Pair via Phone")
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
                        modifier = Modifier.fillMaxWidth(),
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
                        )
                    }
                    item {
                        WearTextFieldCard(
                            label = "Token",
                            value = token,
                            placeholder = "Enrollment token",
                            onValueChange = { token = it },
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
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            if (isEnrolling) {
                                CircularProgressIndicator(modifier = Modifier.size(18.dp))
                            } else {
                                Text("Enroll")
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun WearTextFieldCard(
    label: String,
    value: String,
    placeholder: String,
    onValueChange: (String) -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(14.dp))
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
private fun ConnectionStatusRow(state: WsConnectionState) {
    val copy = SharedCopy.shared.status
    val (dotColor, label) = when (state) {
        is WsConnectionState.Connected -> Color(0xFF81C784) to copy.connected
        WsConnectionState.Connecting -> MaterialTheme.colorScheme.tertiary to copy.connecting
        WsConnectionState.Revoked -> MaterialTheme.colorScheme.error to copy.revoked
        is WsConnectionState.Error -> MaterialTheme.colorScheme.error to copy.error
        WsConnectionState.Disconnected -> MaterialTheme.colorScheme.onSurfaceVariant to copy.offline
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            modifier = Modifier
                .size(8.dp)
                .clip(CircleShape)
                .background(dotColor),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
