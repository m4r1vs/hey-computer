package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.successColor
import kotlinx.coroutines.delay

@Composable
internal fun StatusBanner(
    text: String,
    isError: Boolean,
    modifier: Modifier = Modifier,
) {
    val container = if (isError) {
        MaterialTheme.colorScheme.errorContainer
    } else {
        MaterialTheme.colorScheme.secondaryContainer
    }
    val onContainer = if (isError) {
        MaterialTheme.colorScheme.onErrorContainer
    } else {
        MaterialTheme.colorScheme.onSecondaryContainer
    }
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = ShapeDefaults.Medium,
        color = container,
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.bodySmall,
            color = onContainer,
            modifier = Modifier.padding(12.dp),
        )
    }
}

@Composable
internal fun WsStatusBadge(
    connectionState: WsConnectionState,
    modifier: Modifier = Modifier,
) {
    val status = SharedCopy.shared.status
    val (label, dotColor, containerColor) = when (connectionState) {
        is WsConnectionState.Connected -> Triple(
            status.connected,
            successColor,
            MaterialTheme.colorScheme.secondaryContainer,
        )
        WsConnectionState.Connecting -> Triple(
            status.connecting,
            MaterialTheme.colorScheme.tertiary,
            MaterialTheme.colorScheme.tertiaryContainer,
        )
        WsConnectionState.Revoked -> Triple(
            status.revoked,
            MaterialTheme.colorScheme.error,
            MaterialTheme.colorScheme.errorContainer,
        )
        is WsConnectionState.Error -> Triple(
            status.error,
            MaterialTheme.colorScheme.error,
            MaterialTheme.colorScheme.errorContainer,
        )
        WsConnectionState.Disconnected -> Triple(
            status.offline,
            MaterialTheme.colorScheme.onSurfaceVariant,
            MaterialTheme.colorScheme.surfaceContainerHighest,
        )
    }

    Surface(
        modifier = modifier,
        shape = CircleShape,
        color = containerColor,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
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
                color = MaterialTheme.colorScheme.onSurface,
            )
        }
    }
}

/** The badge while there is something to say: a short reconnect is not worth a flicker. */
@Composable
internal fun ConnectionProblemBadge(connectionState: WsConnectionState) {
    val isOverdue = rememberConnectionOverdue(connectionState)
    if (isOverdue || connectionState is WsConnectionState.Revoked) {
        WsStatusBadge(connectionState = connectionState)
    }
}

/** Whether the connection is missing for longer than a reconnect takes. */
@Composable
internal fun rememberConnectionOverdue(connectionState: WsConnectionState): Boolean {
    val isConnected = connectionState is WsConnectionState.Connected
    var isOverdue by remember { mutableStateOf(false) }
    LaunchedEffect(isConnected) {
        isOverdue = false
        if (!isConnected) {
            delay(CONNECTION_GRACE_MS)
            isOverdue = true
        }
    }
    return isOverdue && !isConnected
}

private const val CONNECTION_GRACE_MS = 1_500L
