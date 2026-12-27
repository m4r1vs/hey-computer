package io.github.m4r1vs.heycomputer.ui.main

import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.HourglassEmpty
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.LookaheadScope
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.ui.components.ExpandChevron
import io.github.m4r1vs.heycomputer.ui.components.expands
import java.util.Locale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * The enrollment by hand. The screen keeps it, so that folding the fields away loses no input and does not
 * cancel an enrollment, which would waste the single-use token.
 */
internal class EnrollmentForm(
    private val repository: HeyComputerBackend,
    private val scope: CoroutineScope,
    initial: EnrollmentState,
) {
    var dashboardUrl by mutableStateOf(initial.dashboardBaseUrl)
        private set
    var apiUrl by mutableStateOf(customApiUrl(initial))
        private set

    // In memory only: saved instance state would write the token to disk.
    var token by mutableStateOf("")
        private set
    var isEnrolling by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    val canEnroll: Boolean get() = !isEnrolling && dashboardUrl.isNotBlank() && token.isNotBlank()

    fun edit(dashboardUrl: String = this.dashboardUrl, apiUrl: String = this.apiUrl, token: String = this.token) {
        this.dashboardUrl = dashboardUrl
        this.apiUrl = apiUrl
        this.token = token
        error = null
    }

    /** Both URLs together, so that an API URL never stays behind for another server's dashboard. */
    fun follow(state: EnrollmentState) {
        if (state.dashboardBaseUrl.isBlank()) return
        dashboardUrl = state.dashboardBaseUrl
        apiUrl = customApiUrl(state)
    }

    fun enroll(onEnrolled: (message: String) -> Unit) {
        isEnrolling = true
        error = null
        scope.launch {
            val result = repository.enroll(dashboardUrl = dashboardUrl, apiUrl = apiUrl, token = token)
            isEnrolling = false
            result.onSuccess {
                token = ""
                onEnrolled("Enrolled as ${it.name} (${it.role.name.lowercase(Locale.ROOT)}).")
            }.onFailure {
                error = it.message ?: "Enrollment failed"
            }
        }
    }
}

/** A phone without a server: the QR code is the way in, and everything else waits for it. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun LookaheadScope.SetupPairing(
    isShown: Boolean,
    form: EnrollmentForm,
    isRevoked: Boolean,
    isScannerUnavailable: Boolean,
    isManual: Boolean,
    onManual: (Boolean) -> Unit,
    onScan: () -> Unit,
    onEnrolled: (message: String) -> Unit,
) {
    SetupSegment(gap = SetupSpace.GROUP, isShown = isShown, top = 0.dp, bottom = 0.dp) {
        if (isRevoked) {
            StatusBanner(
                text = "This device's client certificate was revoked. Mint a new mobile enrollment token on the " +
                    "server and re-enroll.",
                isError = true,
            )
        } else {
            Text(
                text = "Create an enrollment for this phone in the server's dashboard and scan its QR code.",
                style = MaterialTheme.typography.bodyLarge,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
        Spacer(Modifier.height(20.dp))
        val height = ButtonDefaults.LargeContainerHeight
        Button(
            onClick = onScan,
            shapes = ButtonDefaults.shapesFor(height),
            enabled = !form.isEnrolling,
            contentPadding = ButtonDefaults.contentPaddingFor(height),
            modifier = Modifier.fillMaxWidth().heightIn(min = height),
        ) {
            Icon(Icons.Rounded.QrCodeScanner, null, Modifier.size(ButtonDefaults.LargeIconSize))
            Spacer(Modifier.width(ButtonDefaults.LargeIconSpacing))
            Text("Scan QR code", style = ButtonDefaults.textStyleFor(height))
        }
        if (isScannerUnavailable) {
            StatusBanner(
                text = "The QR code scanner is not ready on this phone; try again in a moment or enter the " +
                    "details below.",
                isError = true,
                modifier = Modifier.padding(top = 12.dp),
            )
        }
        Spacer(Modifier.height(8.dp))
        TextButton(
            onClick = { onManual(!isManual) },
            shapes = ButtonDefaults.shapes(),
            modifier = Modifier.align(Alignment.CenterHorizontally).expands(isManual),
        ) {
            Text("Enter manually")
            ExpandChevron(isManual, Modifier.padding(start = 4.dp))
        }
        if (isManual) {
            ManualEntry(form, onEnrolled)
        }
    }
    SetupSegment(gap = 16.dp, isShown = isShown, color = MaterialTheme.colorScheme.surfaceContainerLow) {
        SetupRow(
            icon = Icons.Rounded.HourglassEmpty,
            title = "Everything else comes after",
            line = "The checks and the speech languages",
            titleColor = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ManualEntry(form: EnrollmentForm, onEnrolled: (message: String) -> Unit) {
    var isTokenVisible by remember { mutableStateOf(false) }
    Column(Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SelectionContainer {
            Text(
                "Mint a single-use mobile token on your server with:\n" +
                    "hey-computer server enroll-token --name \"My Phone\" --role mobile",
                style = MaterialTheme.typography.bodySmall,
                fontFamily = FontFamily.Monospace,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        val wide = Modifier.fillMaxWidth()
        OutlinedTextField(
            value = form.dashboardUrl,
            onValueChange = { form.edit(dashboardUrl = it) },
            label = { Text("Dashboard URL") },
            placeholder = { Text("https://hc.example.com") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next),
            modifier = wide,
        )
        OutlinedTextField(
            value = form.apiUrl,
            onValueChange = { form.edit(apiUrl = it) },
            label = { Text("API URL (optional)") },
            placeholder = { Text("https://api.hc.example.com") },
            supportingText = { Text("Leave empty to use api.<dashboard host>.") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next),
            modifier = wide,
        )
        OutlinedTextField(
            value = form.token,
            onValueChange = { form.edit(token = it) },
            label = { Text("Enrollment Token (single-use)") },
            singleLine = true,
            // The keyboard must not learn it either.
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
            visualTransformation = if (isTokenVisible) {
                VisualTransformation.None
            } else {
                PasswordVisualTransformation()
            },
            trailingIcon = {
                IconButton(onClick = { isTokenVisible = !isTokenVisible }) {
                    Icon(
                        if (isTokenVisible) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                        if (isTokenVisible) "Hide token" else "Show token",
                    )
                }
            },
            modifier = wide,
        )
        form.error?.let { StatusBanner(text = it, isError = true) }
        FilledTonalButton(
            onClick = { form.enroll(onEnrolled) },
            shapes = ButtonDefaults.shapes(),
            enabled = form.canEnroll,
            modifier = wide,
        ) {
            AnimatedContent(form.isEnrolling, contentAlignment = Alignment.Center, label = "enroll") { isWaiting ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (isWaiting) {
                        SetupLoadingIndicator(Modifier.size(24.dp))
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(if (isWaiting) "Enrolling…" else "Enroll Device")
                }
            }
        }
    }
}

/** The API URL to show for editing: empty when it is the one derived from the dashboard's. */
private fun customApiUrl(state: EnrollmentState): String =
    state.apiBaseUrl.takeIf { it != UrlNormalizer.suggestApiUrl(state.dashboardBaseUrl) }.orEmpty()
