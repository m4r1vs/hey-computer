package io.github.m4r1vs.heycomputer.ui.main

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import com.google.mlkit.common.MlKitException
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.PairingLink
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

sealed interface PairingState {
    data object None : PairingState
    data object InvalidLink : PairingState

    /** Not a data class, like the link in it. */
    class Asking(
        val link: PairingLink,
        val isEnrolling: Boolean = false,
        val error: String? = null,
    ) : PairingState

    data object Enrolled : PairingState
}

/**
 * The pairing link the user is being asked about. A view model keeps it over a rotation, and in
 * memory only: saved instance state would write the token to disk.
 */
class PairingViewModel(
    private val repository: HeyComputerBackend,
    private val applicationScope: CoroutineScope,
) : ViewModel() {
    private val _state = MutableStateFlow<PairingState>(PairingState.None)
    val state: StateFlow<PairingState> = _state.asStateFlow()

    fun open(text: String) {
        if ((_state.value as? PairingState.Asking)?.isEnrolling == true) return
        _state.value = PairingLink.parse(text)?.let { PairingState.Asking(it) } ?: PairingState.InvalidLink
    }

    fun dismiss() {
        _state.value = PairingState.None
    }

    /** Only ever called from the user's tap. */
    fun enroll() {
        val asking = _state.value as? PairingState.Asking ?: return
        if (asking.isEnrolling) return
        val link = asking.link
        _state.value = PairingState.Asking(link, isEnrolling = true)
        // Not this view model's scope: leaving the app now would waste the single-use token.
        applicationScope.launch {
            _state.value = repository.enroll(dashboardUrl = link.dashboardUrl, apiUrl = "", token = link.token).fold(
                onSuccess = { PairingState.Enrolled },
                onFailure = { PairingState.Asking(link, error = it.message ?: "Enrollment failed") },
            )
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun PairingDialog(
    state: PairingState,
    enrollmentState: EnrollmentState,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    when (state) {
        PairingState.None, PairingState.Enrolled -> Unit

        PairingState.InvalidLink -> AlertDialog(
            onDismissRequest = onDismiss,
            icon = { ReadinessShape(ReadinessSteps.UNPAIRED, isReady = false, DIALOG_SHAPE, color = colors.error) },
            title = { Text("Not a pairing code", textAlign = TextAlign.Center) },
            text = { Text("This is not a valid Hey Computer pairing link. Create a new one in the dashboard.") },
            confirmButton = {
                TextButton(onClick = onDismiss, shapes = ButtonDefaults.shapes()) { Text(SharedCopy.shared.action.close) }
            },
        )

        is PairingState.Asking -> {
            val server = UrlNormalizer.serverName(state.link.dashboardUrl)
            val currentServer = UrlNormalizer.serverName(enrollmentState.dashboardBaseUrl)
                .takeIf { enrollmentState.isEnrolled }
            AlertDialog(
                onDismissRequest = { if (!state.isEnrolling) onDismiss() },
                // The shape of the setup page: it loses its points once there is a server.
                icon = {
                    ReadinessShape(
                        step = if (state.isEnrolling) 1 else ReadinessSteps.UNPAIRED,
                        isReady = false,
                        size = DIALOG_SHAPE,
                        color = if (currentServer == null) colors.primary else colors.error,
                    )
                },
                title = {
                    Text(
                        if (currentServer == null) "Enroll with this server?" else "Replace this phone's enrollment?",
                        textAlign = TextAlign.Center,
                    )
                },
                text = {
                    Column(
                        modifier = Modifier.verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(14.dp),
                    ) {
                        // Never shortened: the end of a host name says whose it is.
                        Surface(
                            modifier = Modifier.fillMaxWidth(),
                            shape = RoundedCornerShape(SetupCorner.OUTER),
                            color = colors.secondaryContainer,
                        ) {
                            Text(
                                text = server,
                                style = MaterialTheme.typography.titleLargeEmphasized,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
                            )
                        }
                        if (currentServer != null && currentServer != server) {
                            StatusBanner(
                                text = "This is a different server. The phone is now enrolled with $currentServer.",
                                isError = true,
                            )
                        }
                        Text(
                            "This server will receive your requests. While remote phone control is on, " +
                                "it can also operate this phone.",
                        )
                        if (currentServer != null) {
                            Text("The current enrollment with $currentServer stays until the new one works.")
                        }
                        if (state.error != null) {
                            StatusBanner(text = state.error, isError = true)
                        }
                    }
                },
                confirmButton = {
                    Button(
                        onClick = onConfirm,
                        shapes = ButtonDefaults.shapes(),
                        enabled = !state.isEnrolling,
                        colors = if (currentServer == null) {
                            ButtonDefaults.buttonColors()
                        } else {
                            ButtonDefaults.buttonColors(containerColor = colors.error, contentColor = colors.onError)
                        },
                    ) {
                        when {
                            state.isEnrolling -> {
                                SetupLoadingIndicator(Modifier.size(20.dp))
                                Spacer(Modifier.width(8.dp))
                                Text("Enrolling…")
                            }
                            currentServer == null -> Text("Enroll")
                            else -> Text("Replace")
                        }
                    }
                },
                dismissButton = {
                    TextButton(onClick = onDismiss, shapes = ButtonDefaults.shapes(), enabled = !state.isEnrolling) {
                        Text(SharedCopy.shared.action.cancel)
                    }
                },
            )
        }
    }
}

private val DIALOG_SHAPE = 72.dp

/**
 * Google Play services shows the camera and hands over only the text, so the app needs no camera
 * permission. They fetch the scanner on its first use, which can fail as well.
 */
fun scanQrCode(context: Context, onText: (String) -> Unit, onUnavailable: () -> Unit) {
    val options = GmsBarcodeScannerOptions.Builder()
        .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
        .build()
    GmsBarcodeScanning.getClient(context, options).startScan()
        .addOnSuccessListener { onText(it.rawValue.orEmpty()) }
        .addOnFailureListener { error ->
            // A second tap while the scanner opens is no failure of the scanner.
            if ((error as? MlKitException)?.errorCode != MlKitException.CODE_SCANNER_TASK_IN_PROGRESS) {
                onUnavailable()
            }
        }
}
