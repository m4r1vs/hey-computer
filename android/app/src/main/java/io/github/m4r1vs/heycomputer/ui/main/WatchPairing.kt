package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularWavyProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.ui.theme.statement
import io.github.m4r1vs.heycomputer.wear.ConnectedWatch
import io.github.m4r1vs.heycomputer.wear.WatchPairingTransport
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

sealed interface WatchPairingState {
    data object None : WatchPairingState
    data object InvalidLink : WatchPairingState

    /** Not a data class, like the [PairingLink] inside it. */
    class Ready(
        val link: PairingLink,
        val watches: List<ConnectedWatch> = emptyList(),
        val isLoadingWatches: Boolean = true,
        val isSending: Boolean = false,
        val error: String? = null,
    ) : WatchPairingState

    data class Sent(val watchName: String) : WatchPairingState
}

class WatchPairingViewModel(
    private val transport: WatchPairingTransport,
    private val applicationScope: CoroutineScope,
) : ViewModel() {
    private val _state = MutableStateFlow<WatchPairingState>(WatchPairingState.None)
    val state: StateFlow<WatchPairingState> = _state.asStateFlow()

    fun open(raw: String) {
        if ((_state.value as? WatchPairingState.Ready)?.isSending == true) return
        val link = PairingLink.parse(raw)
        if (link == null) {
            _state.value = WatchPairingState.InvalidLink
            return
        }
        _state.value = WatchPairingState.Ready(link = link, isLoadingWatches = true)
        refreshWatches()
    }

    fun refreshWatches() {
        val current = _state.value as? WatchPairingState.Ready ?: return
        if (current.isSending) return
        _state.value = WatchPairingState.Ready(
            link = current.link,
            watches = current.watches,
            isLoadingWatches = true,
        )
        applicationScope.launch {
            val result = transport.connectedWatches()
            val latest = _state.value as? WatchPairingState.Ready ?: return@launch
            if (latest.link !== current.link) return@launch
            _state.value = result.fold(
                onSuccess = { watches ->
                    WatchPairingState.Ready(
                        link = latest.link,
                        watches = watches,
                        isLoadingWatches = false,
                    )
                },
                onFailure = { err ->
                    WatchPairingState.Ready(
                        link = latest.link,
                        watches = emptyList(),
                        isLoadingWatches = false,
                        error = err.message ?: "Unable to query connected watches",
                    )
                },
            )
        }
    }

    fun sendTo(watch: ConnectedWatch) {
        val current = _state.value as? WatchPairingState.Ready ?: return
        if (current.isSending) return
        _state.value = WatchPairingState.Ready(
            link = current.link,
            watches = current.watches,
            isLoadingWatches = false,
            isSending = true,
        )
        applicationScope.launch {
            val result = transport.sendPairingLink(watch.id, current.link)
            _state.value = result.fold(
                onSuccess = { WatchPairingState.Sent(watch.displayName) },
                onFailure = { err ->
                    WatchPairingState.Ready(
                        link = current.link,
                        watches = current.watches,
                        isLoadingWatches = false,
                        isSending = false,
                        error = err.message ?: "Failed to send pairing link to ${watch.displayName}",
                    )
                },
            )
        }
    }

    fun dismiss() {
        _state.value = WatchPairingState.None
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun WatchPairingDialog(
    state: WatchPairingState,
    onSend: (ConnectedWatch) -> Unit,
    onRefresh: () -> Unit,
    onDismiss: () -> Unit,
) {
    when (state) {
        WatchPairingState.None -> Unit

        WatchPairingState.InvalidLink -> AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text("Not a pairing code") },
            text = { Text("This is not a valid Hey Computer pairing link. Create a new mobile enrollment token in the dashboard.") },
            confirmButton = {
                TextButton(onClick = onDismiss) { Text(SharedCopy.shared.action.close) }
            },
        )

        is WatchPairingState.Sent -> AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text("Sent to ${state.watchName}") },
            text = { Text("Confirm enrollment on your watch to finish setting it up.") },
            confirmButton = {
                Button(onClick = onDismiss) { Text(SharedCopy.shared.action.done) }
            },
        )

        is WatchPairingState.Ready -> {
            val server = UrlNormalizer.serverName(state.link.dashboardUrl)
            val primaryWatch = state.watches.firstOrNull()
            AlertDialog(
                onDismissRequest = { if (!state.isSending) onDismiss() },
                title = { Text("Send enrollment to watch?") },
                text = {
                    Column(
                        modifier = Modifier.verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text(
                            text = server,
                            style = MaterialTheme.typography.statement,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                        Text(
                            "Your watch will enroll directly with this server using its own certificate so it also works over Wi-Fi without this phone.",
                        )
                        when {
                            state.isLoadingWatches -> Text(
                                text = "Looking for a connected watch…",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )

                            state.watches.isEmpty() -> {
                                StatusBanner(
                                    text = "No connected watch found. Make sure your watch is connected via Bluetooth or Wi-Fi and has Hey Computer installed.",
                                    isError = true,
                                )
                                OutlinedButton(
                                    onClick = onRefresh,
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Text("Retry")
                                }
                            }

                            state.watches.size == 1 -> Text(
                                text = "Watch: ${primaryWatch!!.displayName}",
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.primary,
                            )

                            else -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(
                                    text = "Choose a watch:",
                                    style = MaterialTheme.typography.labelMedium,
                                )
                                for (watch in state.watches) {
                                    Button(
                                        onClick = { onSend(watch) },
                                        enabled = !state.isSending,
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        Text("Send to ${watch.displayName}")
                                    }
                                }
                            }
                        }
                        if (state.error != null) {
                            StatusBanner(text = state.error, isError = true)
                        }
                    }
                },
                confirmButton = {
                    if (state.watches.size == 1 && primaryWatch != null) {
                        Button(
                            onClick = { onSend(primaryWatch) },
                            enabled = !state.isSending && !state.isLoadingWatches,
                        ) {
                            if (state.isSending) {
                                CircularWavyProgressIndicator(modifier = Modifier.size(18.dp))
                            } else {
                                Text("Send to Watch")
                            }
                        }
                    }
                },
                dismissButton = {
                    TextButton(onClick = onDismiss, enabled = !state.isSending) { Text(SharedCopy.shared.action.cancel) }
                },
            )
        }
    }
}
