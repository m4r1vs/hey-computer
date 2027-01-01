package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.ui.components.ExpandChevron
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.components.expands
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** What the user can do about the enrollment, one at a time. */
internal class ServerActions(
    private val repository: HeyComputerBackend,
    private val scope: CoroutineScope,
) {
    enum class Action { TEST, RENEW }

    var running by mutableStateOf<Action?>(null)
        private set
    var result by mutableStateOf<CheckProgress?>(null)
        private set

    /** Whether [result] is one of a test, which the check of the connection shows as well. */
    var isTestResult by mutableStateOf(false)
        private set

    private var lastConnection: WsConnectionState? = null

    fun test() = run(Action.TEST) {
        val whoami = repository.verifyConnection()
        val status = if (whoami.isSuccess) repository.fetchStatus() else null
        whoami.fold(
            onSuccess = { device ->
                val summary = status?.fold(
                    onSuccess = {
                        " · ${SharedCopy.shared.brand.ai} ${it.agent.name.lowercase(Locale.ROOT)}, " +
                            "${it.activeThreads.size} active, ${it.queuedThreads} queued"
                    },
                    onFailure = { " · status unavailable: ${it.message}" },
                ).orEmpty()
                CheckProgress("Connected as ${device.name} (${device.role.name.lowercase(Locale.ROOT)})$summary")
            },
            onFailure = { CheckProgress(it.message ?: "Connection check failed", isError = true) },
        )
    }

    /** What a test said holds only for the [connection] it was made with. */
    fun outdateTest(connection: WsConnectionState) {
        if (lastConnection != null && lastConnection != connection && isTestResult) result = null
        lastConnection = connection
    }

    fun renew() = run(Action.RENEW) {
        repository.renewCertificateIfNeeded(force = true).fold(
            onSuccess = { CheckProgress("Client certificate renewed.") },
            onFailure = { CheckProgress(it.message ?: "Renewal failed", isError = true) },
        )
    }

    fun unenroll() {
        scope.launch {
            repository.unenroll()
            result = null
        }
    }

    private fun run(action: Action, block: suspend () -> CheckProgress) {
        if (running != null) return
        running = action
        result = null
        scope.launch {
            val outcome = block()
            isTestResult = action == Action.TEST
            result = outcome
            running = null
        }
    }
}

/** The enrollment, folded away to one line until something about it is wrong or wanted. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LookaheadScope.SetupServer(
    isShown: Boolean,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    actions: ServerActions,
    isScannerUnavailable: Boolean,
    isExpanded: Boolean,
    onExpanded: (Boolean) -> Unit,
    onScan: () -> Unit,
    onScanForWatch: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    var asksToUnenroll by remember { mutableStateOf(false) }
    val expires = formatDateTime(enrollmentState.expiresAtMs)
    val isExpiring = isExpiringSoon(enrollmentState.expiresAtMs, System.currentTimeMillis())
    SetupSegment(
        gap = 0.dp,
        isShown = isShown,
        layer = 2f,
        bottom = if (isExpanded) SetupCorner.INNER else SetupCorner.OUTER,
        color = colors.surfaceContainer,
        onClick = { onExpanded(!isExpanded) },
        modifier = Modifier.expands(isExpanded),
    ) {
        SetupRow(
            icon = Icons.Rounded.Dns,
            title = UrlNormalizer.serverName(enrollmentState.dashboardBaseUrl),
            line = if (isExpiring) {
                "Certificate expires $expires"
            } else {
                "Enrolled as ${enrollmentState.deviceName.ifBlank { "—" }}"
            },
            isEmphasized = isExpiring,
        ) { ExpandChevron(isExpanded) }
    }
    SetupSegment(
        gap = SetupSpace.SEGMENT,
        isShown = isShown && isExpanded,
        fades = false,
        top = SetupCorner.INNER,
        bottom = SetupCorner.INNER,
        color = colors.surfaceContainer,
    ) {
        Column(
            Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Fact("Device Name", enrollmentState.deviceName.ifBlank { "—" })
            Fact("Device ID", enrollmentState.deviceId, isCode = true)
            Fact("Dashboard", enrollmentState.dashboardBaseUrl)
            Fact("API", enrollmentState.apiBaseUrl)
            val hasExpired = isExpiring && enrollmentState.expiresAtMs <= System.currentTimeMillis()
            Fact(
                "Cert Expires", expires,
                color = if (hasExpired) colors.error else if (isExpiring) colors.primary else colors.onSurface,
            )
            Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                Text("WebSocket", style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant)
                WsStatusBadge(connectionState)
            }
            FlowRow(Modifier.padding(top = 4.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(4.dp)) {
                ActionButton("Test Connection", ServerActions.Action.TEST, actions, actions::test)
                ActionButton("Renew Cert Now", ServerActions.Action.RENEW, actions, actions::renew)
                FilledTonalButton(onClick = onScan, shapes = ButtonDefaults.shapes()) { Text("Scan QR code") }
                FilledTonalButton(onClick = onScanForWatch, shapes = ButtonDefaults.shapes()) { Text("Pair Watch") }
            }
            actions.result?.let {
                StatusBanner(it.text, it.isError, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            }
            if (isScannerUnavailable) {
                StatusBanner(
                    text = "The QR code scanner is not ready on this phone; try again in a moment.",
                    isError = true,
                )
            }
        }
    }
    SetupSegment(
        gap = SetupSpace.SEGMENT,
        isShown = isShown && isExpanded,
        fades = false,
        top = SetupCorner.INNER,
        color = colors.errorContainer,
        onClick = { asksToUnenroll = true }.takeIf { isExpanded },
        modifier = Modifier.semantics { role = Role.Button },
    ) {
        Box(Modifier.fillMaxWidth().defaultMinSize(minHeight = 56.dp), Alignment.Center) {
            Text("Unenroll", style = MaterialTheme.typography.labelLarge, color = colors.onErrorContainer)
        }
    }
    if (asksToUnenroll) {
        AlertDialog(
            onDismissRequest = { asksToUnenroll = false },
            title = { Text("Unenroll this device?") },
            text = {
                Text(
                    "This removes this device's credentials and disconnects from the server. " +
                        "You will need a new enrollment token to reconnect.",
                )
            },
            confirmButton = {
                Button(
                    onClick = {
                        asksToUnenroll = false
                        actions.unenroll()
                    },
                    shapes = ButtonDefaults.shapes(),
                    colors = ButtonDefaults.buttonColors(colors.error, colors.onError),
                ) { Text("Unenroll") }
            },
            dismissButton = {
                TextButton(onClick = { asksToUnenroll = false }, shapes = ButtonDefaults.shapes()) { Text(SharedCopy.shared.action.cancel) }
            },
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ActionButton(label: String, action: ServerActions.Action, actions: ServerActions, onClick: () -> Unit) {
    FilledTonalButton(onClick = onClick, shapes = ButtonDefaults.shapes(), enabled = actions.running == null) {
        if (actions.running == action) {
            SetupLoadingIndicator(Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
        }
        Text(label)
    }
}

/** [label] and [value] on one line, or on two when they do not fit. */
@Composable
private fun Fact(
    label: String,
    value: String,
    isCode: Boolean = false,
    color: Color = MaterialTheme.colorScheme.onSurface,
) {
    val style = MaterialTheme.typography.bodyMedium
    FlowRow(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
        Text(label, Modifier.padding(end = 12.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = style)
        SelectionContainer {
            Text(value, color = color, style = style, fontFamily = if (isCode) FontFamily.Monospace else null)
        }
    }
}

internal fun formatDateTime(epochMs: Long): String {
    if (epochMs <= 0L) return "Unknown"
    return DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm", Locale.getDefault())
        .withZone(ZoneId.systemDefault())
        .format(Instant.ofEpochMilli(epochMs))
}
