package io.github.m4r1vs.heycomputer.ui.main

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.AccessibilityNew
import androidx.compose.material.icons.rounded.Alarm
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DoNotDisturbOn
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.SettingsVoice
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularWavyProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeTopAppBar
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import io.github.m4r1vs.heycomputer.control.PhonePermissionsStatus
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.data.HeyComputerBackend
import io.github.m4r1vs.heycomputer.ui.theme.successColor
import kotlinx.coroutines.delay
import io.github.m4r1vs.heycomputer.data.UrlNormalizer
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechController
import io.github.m4r1vs.heycomputer.stt.SpeechEvent
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.stt.defaultSpeechLanguages
import io.github.m4r1vs.heycomputer.stt.parseConfiguredLanguages
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticStyle
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.haptics.NoOpHapticsPlayer
import io.github.m4r1vs.heycomputer.update.UpdateStatus
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.coroutines.launch

@OptIn(
    ExperimentalMaterial3Api::class,
    ExperimentalMaterial3ExpressiveApi::class,
    ExperimentalLayoutApi::class,
)
@Composable
fun SetupScreen(
    repository: HeyComputerBackend,
    speechController: SpeechController,
    enrollmentState: EnrollmentState,
    connectionState: WsConnectionState,
    hasMicPermission: Boolean,
    isDefaultAssistant: Boolean,
    permissionsStatus: PhonePermissionsStatus,
    speechSupport: SpeechSupportStatus?,
    isCheckingSpeech: Boolean,
    canNavigateBack: Boolean,
    onNavigateBack: () -> Unit,
    onOpenConversations: () -> Unit,
    onRequestMicPermission: () -> Unit,
    onRequestNotificationPermission: () -> Unit,
    onRefreshReadiness: () -> Unit,
    onPairingCode: (String) -> Unit,
    updateStatus: UpdateStatus?,
    onUpdateNow: () -> Unit,
    haptics: HapticsPlayer = NoOpHapticsPlayer,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val scrollBehavior = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()

    var dashboardUrl by remember { mutableStateOf(enrollmentState.dashboardBaseUrl) }
    var apiUrl by remember { mutableStateOf(customApiUrl(enrollmentState)) }
    var token by remember { mutableStateOf("") }
    var showToken by remember { mutableStateOf(false) }
    var showManualEntry by remember { mutableStateOf(false) }
    var scannerUnavailable by remember { mutableStateOf(false) }

    var isEnrolling by remember { mutableStateOf(false) }
    var enrollError by remember { mutableStateOf<String?>(null) }

    var isTestingConnection by remember { mutableStateOf(false) }
    var testResult by remember { mutableStateOf<String?>(null) }
    var testIsError by remember { mutableStateOf(false) }

    var isRenewingCert by remember { mutableStateOf(false) }
    var renewResult by remember { mutableStateOf<String?>(null) }
    var renewIsError by remember { mutableStateOf(false) }

    var showUnenrollDialog by remember { mutableStateOf(false) }

    var preferredLocaleInput by remember { mutableStateOf(enrollmentState.preferredLanguageTag) }
    LaunchedEffect(enrollmentState.preferredLanguageTag) {
        preferredLocaleInput = enrollmentState.preferredLanguageTag
    }
    LaunchedEffect(enrollmentState.dashboardBaseUrl, enrollmentState.apiBaseUrl) {
        // Together, so that an API URL never stays behind for another server's dashboard.
        if (enrollmentState.dashboardBaseUrl.isNotBlank()) {
            dashboardUrl = enrollmentState.dashboardBaseUrl
            apiUrl = customApiUrl(enrollmentState)
        }
    }

    var isDownloadingModel by remember { mutableStateOf(false) }
    var downloadProgress by remember { mutableStateOf<Int?>(null) }
    var downloadStatusText by remember { mutableStateOf<String?>(null) }
    var downloadIsError by remember { mutableStateOf(false) }

    val startScan: () -> Unit = {
        scannerUnavailable = false
        scanQrCode(
            context = context,
            onText = onPairingCode,
            onUnavailable = {
                scannerUnavailable = true
                showManualEntry = true
            },
        )
    }

    Scaffold(
        modifier = Modifier.nestedScroll(scrollBehavior.nestedScrollConnection),
        topBar = {
            LargeTopAppBar(
                title = { Text("Setup") },
                navigationIcon = {
                    if (canNavigateBack) {
                        IconButton(onClick = onNavigateBack) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                                contentDescription = "Back",
                            )
                        }
                    }
                },
                actions = {
                    WsStatusBadge(connectionState = connectionState)
                    Spacer(modifier = Modifier.width(8.dp))
                },
                scrollBehavior = scrollBehavior,
            )
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            // Card 1: Server Enrollment
            Card(
                modifier = Modifier.fillMaxWidth(),
                shape = ShapeDefaults.ExtraLarge,
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                ),
            ) {
                Column(
                    modifier = Modifier.padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.Security,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.primary,
                        )
                        Text(
                            text = "Server Enrollment",
                            style = MaterialTheme.typography.titleLarge,
                        )
                    }

                    if (!enrollmentState.isEnrolled) {
                        if (enrollmentState.revoked) {
                            StatusBanner(
                                text = "This device's client certificate was revoked. Mint a new mobile enrollment token on the server and re-enroll.",
                                isError = true,
                            )
                        } else {
                            Text(
                                text = "Create an enrollment for this phone in the server's dashboard and scan its QR code.",
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }

                        Button(
                            onClick = startScan,
                            enabled = !isEnrolling,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.QrCodeScanner,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Text("Scan QR code")
                        }

                        if (scannerUnavailable) {
                            StatusBanner(
                                text = "The QR code scanner is not ready on this phone; try again in a moment or enter the details below.",
                                isError = true,
                            )
                        }

                        TextButton(
                            onClick = { showManualEntry = !showManualEntry },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("Enter manually")
                            Icon(
                                imageVector = if (showManualEntry) {
                                    Icons.Rounded.ExpandLess
                                } else {
                                    Icons.Rounded.ExpandMore
                                },
                                contentDescription = if (showManualEntry) "Hide fields" else "Show fields",
                            )
                        }

                        if (showManualEntry) {
                            Text(
                                text = "Mint a single-use mobile token on your server with:\nhey-computer server enroll-token --name \"S24 Ultra\" --role mobile",
                                style = MaterialTheme.typography.bodySmall,
                                fontFamily = FontFamily.Monospace,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )

                            OutlinedTextField(
                                value = dashboardUrl,
                                onValueChange = { newValue ->
                                    dashboardUrl = newValue
                                    enrollError = null
                                },
                                label = { Text("Dashboard URL") },
                                placeholder = { Text("https://hc.example.com") },
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                                modifier = Modifier.fillMaxWidth(),
                            )

                            OutlinedTextField(
                                value = apiUrl,
                                onValueChange = { newValue ->
                                    apiUrl = newValue
                                    enrollError = null
                                },
                                label = { Text("API URL (optional)") },
                                placeholder = { Text("https://api.hc.example.com") },
                                supportingText = {
                                    Text("Leave empty to use api.<dashboard host>.")
                                },
                                singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                                modifier = Modifier.fillMaxWidth(),
                            )

                            OutlinedTextField(
                                value = token,
                                onValueChange = {
                                    token = it
                                    enrollError = null
                                },
                                label = { Text("Enrollment Token (single-use)") },
                                singleLine = true,
                                visualTransformation = if (showToken) {
                                    VisualTransformation.None
                                } else {
                                    PasswordVisualTransformation()
                                },
                                trailingIcon = {
                                    IconButton(onClick = { showToken = !showToken }) {
                                        Icon(
                                            imageVector = if (showToken) {
                                                Icons.Rounded.VisibilityOff
                                            } else {
                                                Icons.Rounded.Visibility
                                            },
                                            contentDescription = if (showToken) "Hide token" else "Show token",
                                        )
                                    }
                                },
                                modifier = Modifier.fillMaxWidth(),
                            )

                            if (enrollError != null) {
                                StatusBanner(text = enrollError!!, isError = true)
                            }

                            Button(
                                onClick = {
                                    isEnrolling = true
                                    enrollError = null
                                    testResult = null
                                    renewResult = null
                                    scope.launch {
                                        val result = repository.enroll(
                                            dashboardUrl = dashboardUrl,
                                            apiUrl = apiUrl,
                                            token = token,
                                        )
                                        isEnrolling = false
                                        result.onSuccess {
                                            token = ""
                                            testResult = "Enrolled as ${it.name} (${it.role.name.lowercase(Locale.ROOT)})."
                                            testIsError = false
                                            onRefreshReadiness()
                                        }.onFailure { error ->
                                            enrollError = error.message ?: "Enrollment failed"
                                        }
                                    }
                                },
                                enabled = !isEnrolling &&
                                    dashboardUrl.isNotBlank() &&
                                    token.isNotBlank(),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                if (isEnrolling) {
                                    CircularWavyProgressIndicator(
                                        modifier = Modifier.size(18.dp),
                                        color = MaterialTheme.colorScheme.onPrimary,
                                    )
                                    Spacer(modifier = Modifier.width(10.dp))
                                    Text("Enrolling…")
                                } else {
                                    Text("Enroll Device")
                                }
                            }
                        }
                    } else {
                        Surface(
                            modifier = Modifier.fillMaxWidth(),
                            shape = ShapeDefaults.Large,
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        ) {
                            Column(
                                modifier = Modifier.padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                KeyValueRow(label = "Device Name", value = enrollmentState.deviceName.ifBlank { "—" })
                                KeyValueRow(
                                    label = "Device ID",
                                    value = enrollmentState.deviceId,
                                    monospace = true,
                                    selectable = true,
                                )
                                KeyValueRow(label = "Dashboard", value = enrollmentState.dashboardBaseUrl)
                                KeyValueRow(label = "API", value = enrollmentState.apiBaseUrl)
                                KeyValueRow(
                                    label = "Cert Expires",
                                    value = formatDateTime(enrollmentState.expiresAtMs),
                                    valueColor = if (isExpiringSoon(enrollmentState.expiresAtMs)) {
                                        MaterialTheme.colorScheme.error
                                    } else {
                                        MaterialTheme.colorScheme.onSurface
                                    },
                                )
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = "WebSocket",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    WsStatusBadge(connectionState = connectionState)
                                }
                            }
                        }

                        if (testResult != null) {
                            StatusBanner(text = testResult!!, isError = testIsError)
                        }
                        if (renewResult != null) {
                            StatusBanner(text = renewResult!!, isError = renewIsError)
                        }
                        if (scannerUnavailable) {
                            StatusBanner(
                                text = "The QR code scanner is not ready on this phone; try again in a moment.",
                                isError = true,
                            )
                        }

                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            FilledTonalButton(
                                onClick = {
                                    isTestingConnection = true
                                    testResult = null
                                    scope.launch {
                                        val whoami = repository.verifyConnection()
                                        val status = if (whoami.isSuccess) repository.fetchStatus() else null
                                        isTestingConnection = false
                                        whoami.onSuccess { device ->
                                            val statusSummary = status?.getOrNull()?.let { s ->
                                                " | agent=${s.agent.name.lowercase(Locale.ROOT)}, " +
                                                    "active=${s.activeThreads.size}, " +
                                                    "queued=${s.queuedThreads}, " +
                                                    "attention=${s.needsAttentionCount}, " +
                                                    "handled=${s.handled}"
                                            } ?: status?.exceptionOrNull()?.let { err ->
                                                " | status error: ${err.message}"
                                            }.orEmpty()
                                            testResult = "/v1/whoami ok: ${device.name} " +
                                                "(${device.role.name.lowercase(Locale.ROOT)}, online=${device.online})$statusSummary"
                                            testIsError = false
                                        }.onFailure { err ->
                                            testResult = err.message ?: "Connection check failed"
                                            testIsError = true
                                        }
                                    }
                                },
                                enabled = !isTestingConnection && !isRenewingCert,
                            ) {
                                if (isTestingConnection) {
                                    CircularWavyProgressIndicator(modifier = Modifier.size(16.dp))
                                    Spacer(modifier = Modifier.width(8.dp))
                                }
                                Text("Test Connection")
                            }

                            FilledTonalButton(
                                onClick = {
                                    isRenewingCert = true
                                    renewResult = null
                                    scope.launch {
                                        val result = repository.renewCertificateIfNeeded(force = true)
                                        isRenewingCert = false
                                        result.onSuccess {
                                            renewResult = "Client certificate renewed."
                                            renewIsError = false
                                        }.onFailure { err ->
                                            renewResult = err.message ?: "Renewal failed"
                                            renewIsError = true
                                        }
                                    }
                                },
                                enabled = !isRenewingCert && !isTestingConnection,
                            ) {
                                if (isRenewingCert) {
                                    CircularWavyProgressIndicator(modifier = Modifier.size(16.dp))
                                    Spacer(modifier = Modifier.width(8.dp))
                                }
                                Text("Renew Cert Now")
                            }

                            FilledTonalButton(onClick = startScan) {
                                Text("Scan QR code")
                            }

                            OutlinedButton(
                                onClick = { showUnenrollDialog = true },
                                colors = ButtonDefaults.outlinedButtonColors(
                                    contentColor = MaterialTheme.colorScheme.error,
                                ),
                            ) {
                                Text("Unenroll")
                            }
                        }

                        Button(
                            onClick = onOpenConversations,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("Open Conversations")
                        }
                    }
                }
            }

            // Card 2: Galaxy S24 Ultra Readiness Checklist
            Card(
                modifier = Modifier.fillMaxWidth(),
                shape = ShapeDefaults.ExtraLarge,
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                ),
            ) {
                Column(
                    modifier = Modifier.padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "Galaxy S24 Ultra Readiness",
                            style = MaterialTheme.typography.titleLarge,
                        )
                        IconButton(onClick = onRefreshReadiness) {
                            Icon(
                                imageVector = Icons.Rounded.Refresh,
                                contentDescription = "Refresh readiness checks",
                            )
                        }
                    }

                    // 1. Enrolled & mTLS Connected
                    val mTlsReady = enrollmentState.isEnrolled && connectionState is WsConnectionState.Connected
                    val mTlsWarning = enrollmentState.isEnrolled && !mTlsReady
                    ReadinessItem(
                        icon = Icons.Rounded.Security,
                        title = "Enrolled & mTLS Connected",
                        status = when {
                            mTlsReady -> "Connected"
                            enrollmentState.revoked -> "Revoked"
                            mTlsWarning -> connectionStatusLabel(connectionState)
                            else -> "Not enrolled"
                        },
                        state = when {
                            mTlsReady -> CheckState.OK
                            mTlsWarning -> CheckState.WARN
                            else -> CheckState.PENDING
                        },
                    )

                    // 2. Microphone Permission
                    ReadinessItem(
                        icon = Icons.Rounded.Mic,
                        title = "Microphone Permission",
                        status = if (hasMicPermission) "Granted (RECORD_AUDIO)" else "Needed for voice input",
                        state = if (hasMicPermission) CheckState.OK else CheckState.PENDING,
                        action = if (!hasMicPermission) {
                            {
                                FilledTonalButton(onClick = onRequestMicPermission) {
                                    Text("Grant")
                                }
                            }
                        } else {
                            null
                        },
                    )

                    // 3. Notifications
                    ReadinessItem(
                        icon = Icons.Rounded.Notifications,
                        title = "Notifications",
                        status = if (permissionsStatus.notificationsGranted) {
                            "Granted"
                        } else {
                            "Needed for background & scheduled alerts"
                        },
                        state = if (permissionsStatus.notificationsGranted) CheckState.OK else CheckState.PENDING,
                        action = if (!permissionsStatus.notificationsGranted) {
                            {
                                FilledTonalButton(onClick = onRequestNotificationPermission) {
                                    Text("Grant")
                                }
                            }
                        } else {
                            null
                        },
                    )

                    // 4. Live Updates / Now Bar
                    ReadinessItem(
                        icon = Icons.Rounded.NotificationsActive,
                        title = "Live Updates / Now Bar",
                        status = if (permissionsStatus.promotedNotificationsAllowed) {
                            "Allowed"
                        } else {
                            "Enable for Dynamic Island / Now Bar live progress"
                        },
                        state = if (permissionsStatus.promotedNotificationsAllowed) CheckState.OK else CheckState.PENDING,
                        action = {
                            FilledTonalButton(onClick = { openNotificationPromotionSettings(context) }) {
                                Text("Open Settings")
                            }
                        },
                    )

                    // 5. Default Digital Assistant
                    ReadinessItem(
                        icon = Icons.Rounded.SettingsVoice,
                        title = "Default Digital Assistant",
                        status = if (isDefaultAssistant) "Hey Computer is active" else "Not set as default",
                        state = if (isDefaultAssistant) CheckState.OK else CheckState.PENDING,
                        detail = "Samsung Galaxy: Settings → Advanced features → Side button → Long press → Digital assistant",
                        action = {
                            FilledTonalButton(onClick = { openVoiceInputSettings(context) }) {
                                Text("Open Settings")
                            }
                        },
                    )

                    // 6. On-Device Speech Model
                    val defaultLanguages = remember { defaultSpeechLanguages() }
                    val configuredLanguages = remember(speechSupport, preferredLocaleInput, defaultLanguages) {
                        speechSupport?.configuredLanguages?.takeIf { it.isNotEmpty() }
                            ?: parseConfiguredLanguages(preferredLocaleInput.ifBlank { null })
                    }
                    val readyLanguages = speechSupport?.readyLanguages.orEmpty()
                    val missingLanguages = speechSupport?.missingLanguages.orEmpty()
                    val speechState = when {
                        speechSupport == null -> CheckState.PENDING
                        !speechSupport.available -> CheckState.WARN
                        readyLanguages.isNotEmpty() && missingLanguages.isEmpty() -> CheckState.OK
                        speechSupport.resolvedLanguageTag != null && !speechSupport.needsDownload && missingLanguages.isEmpty() -> CheckState.OK
                        else -> CheckState.WARN
                    }
                    val downloadTargets = remember(missingLanguages, configuredLanguages, speechSupport) {
                        when {
                            missingLanguages.isNotEmpty() -> missingLanguages
                            configuredLanguages.isNotEmpty() -> configuredLanguages
                            !speechSupport?.resolvedLanguageTag.isNullOrBlank() ->
                                listOf(speechSupport.resolvedLanguageTag)
                            else -> defaultLanguages
                        }
                    }

                    val speechStatusLine = when {
                        isCheckingSpeech -> "Checking on-device support…"
                        speechSupport == null -> "Not checked yet"
                        !speechSupport.available -> "Unavailable on this device"
                        readyLanguages.isNotEmpty() && missingLanguages.isEmpty() ->
                            "Ready (${readyLanguages.joinToString(", ")})"
                        readyLanguages.isNotEmpty() && missingLanguages.isNotEmpty() ->
                            "Partial: ${readyLanguages.joinToString(", ")} ready — download ${missingLanguages.joinToString(", ")}"
                        missingLanguages.isNotEmpty() ->
                            "Download needed (${missingLanguages.joinToString(", ")})"
                        speechSupport.resolvedLanguageTag != null && !speechSupport.needsDownload ->
                            "Ready (${speechSupport.resolvedLanguageTag})"
                        !speechSupport.canCheckSupport ->
                            "Support list unavailable (will try ${configuredLanguages.joinToString(", ")})"
                        else -> "Download needed (${configuredLanguages.joinToString(", ")})"
                    }

                    ReadinessItem(
                        icon = Icons.Rounded.Download,
                        title = "On-Device Speech Model",
                        status = speechStatusLine,
                        state = speechState,
                        detail = buildString {
                            if (speechSupport != null) {
                                if (speechSupport.installedLanguages.isNotEmpty()) {
                                    append("Installed: ")
                                    append(speechSupport.installedLanguages.joinToString(", "))
                                } else if (speechSupport.canCheckSupport) {
                                    append("Installed: none reported")
                                }
                                if (speechSupport.pendingLanguages.isNotEmpty()) {
                                    if (isNotEmpty()) append('\n')
                                    append("Pending: ")
                                    append(speechSupport.pendingLanguages.joinToString(", "))
                                }
                                if (speechSupport.errorMessage != null) {
                                    if (isNotEmpty()) append('\n')
                                    append(speechSupport.errorMessage)
                                }
                            }
                        }.ifBlank { null },
                        extraContent = {
                            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    OutlinedTextField(
                                        value = preferredLocaleInput,
                                        onValueChange = { preferredLocaleInput = it },
                                        label = { Text("Speech languages (comma-separated)") },
                                        placeholder = { Text(defaultLanguages.joinToString(", ")) },
                                        singleLine = true,
                                        modifier = Modifier.weight(1f),
                                    )
                                    FilledTonalButton(
                                        onClick = {
                                            val tag = parseConfiguredLanguages(preferredLocaleInput)
                                                .joinToString(", ")
                                            preferredLocaleInput = tag
                                            scope.launch {
                                                repository.setPreferredLanguageTag(tag)
                                                onRefreshReadiness()
                                            }
                                        },
                                    ) {
                                        Text("Save")
                                    }
                                }

                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    listOf(
                                        "EN-US + DE-DE" to "en-US, de-DE",
                                        "EN-GB + DE-DE" to "en-GB, de-DE",
                                    ).forEach { (label, preset) ->
                                        OutlinedButton(
                                            onClick = {
                                                preferredLocaleInput = preset
                                                scope.launch {
                                                    repository.setPreferredLanguageTag(preset)
                                                    onRefreshReadiness()
                                                }
                                            },
                                        ) {
                                            Text(label)
                                        }
                                    }
                                }

                                Text(
                                    text = "Regional units (Celsius/metric) stay preserved; Android speech tags strip -u-* extensions automatically.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )

                                if (isDownloadingModel) {
                                    val progress = downloadProgress
                                    if (progress != null) {
                                        LinearWavyProgressIndicator(
                                            progress = { progress / 100f },
                                            modifier = Modifier.fillMaxWidth(),
                                        )
                                    } else {
                                        LinearWavyProgressIndicator(modifier = Modifier.fillMaxWidth())
                                    }
                                }

                                if (downloadStatusText != null) {
                                    Text(
                                        text = downloadStatusText!!,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = if (downloadIsError) {
                                            MaterialTheme.colorScheme.error
                                        } else {
                                            MaterialTheme.colorScheme.onSurfaceVariant
                                        },
                                    )
                                }

                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    FilledTonalButton(
                                        onClick = {
                                            val queue = downloadTargets.toList()
                                            isDownloadingModel = true
                                            downloadProgress = null
                                            downloadIsError = false
                                            downloadStatusText = "Requesting download for ${queue.joinToString(", ")}…"

                                            fun downloadNext(index: Int) {
                                                if (index >= queue.size) {
                                                    isDownloadingModel = false
                                                    downloadProgress = 100
                                                    downloadIsError = false
                                                    downloadStatusText = "Downloaded ${queue.joinToString(", ")}."
                                                    onRefreshReadiness()
                                                    return
                                                }
                                                val tag = queue[index]
                                                val stepPrefix = "(${index + 1}/${queue.size})"
                                                downloadProgress = null
                                                downloadStatusText = "Requesting $tag $stepPrefix…"
                                                speechController.downloadModel(tag) { event ->
                                                    when (event) {
                                                        is SpeechEvent.ModelDownloading -> {
                                                            isDownloadingModel = true
                                                            downloadIsError = false
                                                            downloadProgress = event.progressPercent
                                                            downloadStatusText = when {
                                                                event.progressPercent != null ->
                                                                    "Downloading ${event.languageTag} $stepPrefix: ${event.progressPercent}%"
                                                                event.isScheduled ->
                                                                    "Download scheduled for ${event.languageTag} $stepPrefix"
                                                                else ->
                                                                    "Downloading ${event.languageTag} $stepPrefix…"
                                                            }
                                                        }

                                                        is SpeechEvent.ModelDownloadComplete -> {
                                                            downloadStatusText = "Downloaded ${event.languageTag} $stepPrefix."
                                                            downloadNext(index + 1)
                                                        }

                                                        is SpeechEvent.ModelDownloadFailed -> {
                                                            isDownloadingModel = false
                                                            downloadProgress = null
                                                            downloadIsError = true
                                                            downloadStatusText = "${event.languageTag}: ${event.message}"
                                                        }

                                                        is SpeechEvent.Unavailable -> {
                                                            isDownloadingModel = false
                                                            downloadProgress = null
                                                            downloadIsError = true
                                                            downloadStatusText = event.reason
                                                        }

                                                        else -> Unit
                                                    }
                                                }
                                            }
                                            downloadNext(0)
                                        },
                                        enabled = !isDownloadingModel && (speechSupport?.available != false),
                                    ) {
                                        Text(if (missingLanguages.isNotEmpty()) "Download Missing Models" else "Download Models")
                                    }

                                    OutlinedButton(onClick = onRefreshReadiness) {
                                        Text("Recheck")
                                    }
                                }
                            }
                        },
                    )
                }
            }

            // Card 3: Phone Control & Permissions
            Card(
                modifier = Modifier.fillMaxWidth(),
                shape = ShapeDefaults.ExtraLarge,
                colors = CardDefaults.cardColors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                ),
            ) {
                Column(
                    modifier = Modifier.padding(20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text(
                        text = "Phone Control & Permissions",
                        style = MaterialTheme.typography.titleLarge,
                    )

                    Surface(
                        modifier = Modifier.fillMaxWidth(),
                        shape = ShapeDefaults.Large,
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = "Allow remote phone control",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.Medium,
                                )
                                Text(
                                    text = if (enrollmentState.remoteControlEnabled) {
                                        "Server may invoke enabled phone capabilities during human turns"
                                    } else {
                                        "Kill-switch active — all remote phone capabilities disabled"
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            Switch(
                                checked = enrollmentState.remoteControlEnabled,
                                onCheckedChange = { enabled ->
                                    scope.launch {
                                        repository.setRemoteControlEnabled(enabled)
                                    }
                                },
                            )
                        }
                    }

                    val installedFromFile = remember { isInstalledFromFile(context) }

                    // 1. Clock & Alarms
                    ReadinessItem(
                        icon = Icons.Rounded.Alarm,
                        title = "Clock & Alarms",
                        status = if (permissionsStatus.clockReady) {
                            "Ready (SET_ALARM)"
                        } else {
                            "No clock app resolved"
                        },
                        state = if (permissionsStatus.clockReady) CheckState.OK else CheckState.WARN,
                    )

                    // 2. Accessibility Service
                    ReadinessItem(
                        icon = Icons.Rounded.AccessibilityNew,
                        title = "Accessibility Service",
                        status = if (permissionsStatus.accessibilityEnabled) {
                            "Active (UI, Stopwatch & Screenshots)"
                        } else {
                            "Off — needed for Stopwatch & UI automation"
                        },
                        state = if (permissionsStatus.accessibilityEnabled) CheckState.OK else CheckState.PENDING,
                        detail = RESTRICTED_SETTINGS_HELP.takeIf {
                            installedFromFile && !permissionsStatus.accessibilityEnabled
                        },
                        action = {
                            RestrictedSettingActions(
                                showAppInfo = installedFromFile && !permissionsStatus.accessibilityEnabled,
                                onOpenSettings = {
                                    openSettingsAction(context, Settings.ACTION_ACCESSIBILITY_SETTINGS)
                                },
                            )
                        },
                    )

                    // 3. Notification Access
                    ReadinessItem(
                        icon = Icons.Rounded.Notifications,
                        title = "Notification Access",
                        status = if (permissionsStatus.notificationListenerEnabled) {
                            "Active"
                        } else {
                            "Off — needed for notifications & media control"
                        },
                        state = if (permissionsStatus.notificationListenerEnabled) CheckState.OK else CheckState.PENDING,
                        detail = RESTRICTED_SETTINGS_HELP.takeIf {
                            installedFromFile && !permissionsStatus.notificationListenerEnabled
                        },
                        action = {
                            RestrictedSettingActions(
                                showAppInfo = installedFromFile && !permissionsStatus.notificationListenerEnabled,
                                onOpenSettings = {
                                    openSettingsAction(context, Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)
                                },
                            )
                        },
                    )

                    // 4. Do Not Disturb Access
                    ReadinessItem(
                        icon = Icons.Rounded.DoNotDisturbOn,
                        title = "Do Not Disturb Access",
                        status = if (permissionsStatus.dndAccessGranted) {
                            "Granted"
                        } else {
                            "Needed for DND & silent ringer"
                        },
                        state = if (permissionsStatus.dndAccessGranted) CheckState.OK else CheckState.PENDING,
                        action = {
                            FilledTonalButton(
                                onClick = {
                                    openSettingsAction(
                                        context,
                                        Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS,
                                    )
                                },
                            ) {
                                Text("Open Settings")
                            }
                        },
                    )

                    // 5. Modify System Settings
                    ReadinessItem(
                        icon = Icons.Rounded.Tune,
                        title = "Modify System Settings",
                        status = if (permissionsStatus.writeSettingsGranted) {
                            "Granted"
                        } else {
                            "Needed for brightness & screen timeout"
                        },
                        state = if (permissionsStatus.writeSettingsGranted) CheckState.OK else CheckState.PENDING,
                        action = {
                            FilledTonalButton(
                                onClick = { openWriteSettings(context) },
                            ) {
                                Text("Open Settings")
                            }
                        },
                    )
                }
            }

            // Card 4: App Updates. A debug build has none.
            if (updateStatus != null && enrollmentState.isEnrolled) {
                AppUpdatesCard(
                    isAutomatic = enrollmentState.autoUpdateEnabled,
                    status = updateStatus,
                    installsAllowed = permissionsStatus.packageInstallsAllowed,
                    onSetAutomatic = { enabled ->
                        scope.launch {
                            repository.setAutoUpdateEnabled(enabled)
                        }
                    },
                    onUpdateNow = onUpdateNow,
                )
            }

            // Card 5: Haptics Prototype
            HapticsPrototypeCard(
                enrollmentState = enrollmentState,
                haptics = haptics,
                onSetEnabled = { enabled ->
                    scope.launch {
                        repository.setHapticsEnabled(enabled)
                    }
                },
                onSelectStyle = { style ->
                    scope.launch {
                        repository.setHapticStyle(style.id)
                    }
                    haptics.preview(HapticCue.OVERLAY_OPEN, style)
                },
            )

            Spacer(modifier = Modifier.height(16.dp))
        }
    }

    if (showUnenrollDialog) {
        AlertDialog(
            onDismissRequest = { showUnenrollDialog = false },
            title = { Text("Unenroll this device?") },
            text = {
                Text("This deletes the client certificate and key from AndroidKeyStore and disconnects from the server. You will need a new enrollment token to reconnect.")
            },
            confirmButton = {
                Button(
                    onClick = {
                        showUnenrollDialog = false
                        scope.launch {
                            repository.unenroll()
                            testResult = null
                            renewResult = null
                        }
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                ) {
                    Text("Unenroll")
                }
            },
            dismissButton = {
                TextButton(onClick = { showUnenrollDialog = false }) {
                    Text("Cancel")
                }
            },
        )
    }
}

/** The API URL to show for editing: empty when it is the one derived from the dashboard's. */
private fun customApiUrl(state: EnrollmentState): String =
    state.apiBaseUrl.takeIf { it != UrlNormalizer.suggestApiUrl(state.dashboardBaseUrl) }.orEmpty()

private enum class CheckState { OK, WARN, PENDING }

@Composable
private fun AppUpdatesCard(
    isAutomatic: Boolean,
    status: UpdateStatus,
    installsAllowed: Boolean,
    onSetAutomatic: (Boolean) -> Unit,
    onUpdateNow: () -> Unit,
) {
    val context = LocalContext.current
    // An installation ends this process, so the time cannot change while this is shown
    val installedAt = remember(context) {
        formatDateTime(context.packageManager.getPackageInfo(context.packageName, 0).lastUpdateTime)
    }
    Card(
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.ExtraLarge,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "App Updates",
                style = MaterialTheme.typography.titleLarge,
            )

            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = ShapeDefaults.Large,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "Update automatically",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Medium,
                        )
                        Text(
                            text = "Installs what your server publishes, on Wi-Fi and while the screen is off",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = isAutomatic,
                        onCheckedChange = onSetAutomatic,
                    )
                }
            }

            ReadinessItem(
                icon = Icons.Rounded.Security,
                title = "Install Unknown Apps",
                status = if (installsAllowed) "Allowed" else "Needed for this app to update itself",
                state = if (installsAllowed) CheckState.OK else CheckState.PENDING,
                action = {
                    FilledTonalButton(
                        onClick = { openAppSettings(context, Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES) },
                    ) {
                        Text("Open Settings")
                    }
                },
            )

            ReadinessItem(
                icon = Icons.Rounded.Download,
                title = "This App",
                status = when (status) {
                    UpdateStatus.Unknown -> "Not checked yet"
                    UpdateStatus.Checking -> "Checking…"
                    UpdateStatus.UpToDate -> "Up to date"
                    UpdateStatus.NotOffered -> "The server publishes no app"
                    UpdateStatus.NotAllowed -> "Update available — allow installs first"
                    is UpdateStatus.Downloading -> "Downloading: ${status.percent}%"
                    UpdateStatus.Waiting -> "Update ready — installs while the screen is off"
                    UpdateStatus.Installing -> "Installing — the app closes for it"
                    UpdateStatus.NeedsConfirmation -> "Update ready — Android wants you to confirm it"
                    is UpdateStatus.Failed -> status.message
                } + "\nInstalled $installedAt",
                state = when (status) {
                    UpdateStatus.UpToDate -> CheckState.OK
                    is UpdateStatus.Failed -> CheckState.WARN
                    else -> CheckState.PENDING
                },
                action = {
                    FilledTonalButton(
                        onClick = onUpdateNow,
                        enabled = status !is UpdateStatus.Downloading &&
                            status != UpdateStatus.Checking &&
                            status != UpdateStatus.Installing,
                    ) {
                        Text("Update Now")
                    }
                },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HapticsPrototypeCard(
    enrollmentState: EnrollmentState,
    haptics: HapticsPlayer,
    onSetEnabled: (Boolean) -> Unit,
    onSelectStyle: (HapticStyle) -> Unit,
) {
    val activeStyle = HapticStyle.fromId(enrollmentState.hapticStyle)
    val cueButtons = remember {
        listOf(
            HapticCue.OVERLAY_OPEN to "Overlay Open",
            HapticCue.SWITCH_TO_TYPING to "Switch to Typing",
            HapticCue.MESSAGE_SENT to "Message Sent",
            HapticCue.MESSAGE_RECEIVED to "Message Received",
            HapticCue.LOCAL_ACTION_DONE to "Local Timer",
            HapticCue.QUESTION_ASKED to "Question",
            HapticCue.ERROR to "Error",
        )
    }

    Card(
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.ExtraLarge,
        colors = CardDefaults.cardColors(
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ),
    ) {
        Column(
            modifier = Modifier.padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Haptics Prototype",
                style = MaterialTheme.typography.titleLarge,
            )

            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = ShapeDefaults.Large,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "Haptic feedback",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Medium,
                        )
                        Text(
                            text = "Uses Touch Haptics so cues stay active while silent",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Switch(
                        checked = enrollmentState.hapticsEnabled,
                        onCheckedChange = onSetEnabled,
                    )
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "Style",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    HapticStyle.entries.forEach { style ->
                        FilterChip(
                            selected = style == activeStyle,
                            onClick = { onSelectStyle(style) },
                            label = { Text(style.label) },
                        )
                    }
                }
                Text(
                    text = activeStyle.subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "Preview cues",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    cueButtons.forEach { (cue, label) ->
                        FilledTonalButton(
                            onClick = { haptics.preview(cue, activeStyle) },
                        ) {
                            Text(label)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ReadinessItem(
    icon: ImageVector,
    title: String,
    status: String,
    state: CheckState,
    detail: String? = null,
    action: (@Composable () -> Unit)? = null,
    extraContent: (@Composable () -> Unit)? = null,
) {
    val (badgeIcon, badgeColor) = when (state) {
        CheckState.OK -> Icons.Rounded.CheckCircle to successColor
        CheckState.WARN -> Icons.Rounded.WarningAmber to MaterialTheme.colorScheme.tertiary
        CheckState.PENDING -> Icons.Rounded.ErrorOutline to MaterialTheme.colorScheme.onSurfaceVariant
    }

    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = ShapeDefaults.Large,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Medium,
                    )
                    Text(
                        text = status,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Icon(
                    imageVector = badgeIcon,
                    contentDescription = status,
                    tint = badgeColor,
                    modifier = Modifier.size(22.dp),
                )
            }

            if (detail != null) {
                Text(
                    text = detail,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            if (action != null) {
                Box(modifier = Modifier.align(Alignment.End)) {
                    action()
                }
            }

            if (extraContent != null) {
                extraContent()
            }
        }
    }
}

/** For the two settings that Android restricts in an app installed from a file. */
@Composable
private fun RestrictedSettingActions(showAppInfo: Boolean, onOpenSettings: () -> Unit) {
    val context = LocalContext.current
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (showAppInfo) {
            OutlinedButton(onClick = { openAppInfo(context) }) {
                Text("App info")
            }
        }
        FilledTonalButton(onClick = onOpenSettings) {
            Text("Open Settings")
        }
    }
}

@Composable
private fun KeyValueRow(
    label: String,
    value: String,
    monospace: Boolean = false,
    selectable: Boolean = false,
    valueColor: Color = MaterialTheme.colorScheme.onSurface,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.Top,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(end = 12.dp),
        )
        val content: @Composable () -> Unit = {
            Text(
                text = value,
                style = MaterialTheme.typography.bodySmall,
                fontFamily = if (monospace) FontFamily.Monospace else null,
                color = valueColor,
            )
        }
        if (selectable) {
            SelectionContainer { content() }
        } else {
            content()
        }
    }
}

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
    val (label, dotColor, containerColor) = when (connectionState) {
        is WsConnectionState.Connected -> Triple(
            "Connected",
            successColor,
            MaterialTheme.colorScheme.secondaryContainer,
        )
        WsConnectionState.Connecting -> Triple(
            "Connecting",
            MaterialTheme.colorScheme.tertiary,
            MaterialTheme.colorScheme.tertiaryContainer,
        )
        WsConnectionState.Revoked -> Triple(
            "Revoked",
            MaterialTheme.colorScheme.error,
            MaterialTheme.colorScheme.errorContainer,
        )
        is WsConnectionState.Error -> Triple(
            "Error",
            MaterialTheme.colorScheme.error,
            MaterialTheme.colorScheme.errorContainer,
        )
        WsConnectionState.Disconnected -> Triple(
            "Offline",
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
    val isConnected = connectionState is WsConnectionState.Connected
    var isOverdue by remember { mutableStateOf(false) }
    LaunchedEffect(isConnected) {
        isOverdue = false
        if (!isConnected) {
            delay(CONNECTION_GRACE_MS)
            isOverdue = true
        }
    }
    if (!isConnected && (isOverdue || connectionState is WsConnectionState.Revoked)) {
        WsStatusBadge(connectionState = connectionState)
    }
}

private const val CONNECTION_GRACE_MS = 1_500L

private fun connectionStatusLabel(connectionState: WsConnectionState): String =
    when (connectionState) {
        is WsConnectionState.Connected -> "Connected"
        WsConnectionState.Connecting -> "Connecting…"
        WsConnectionState.Revoked -> "Revoked"
        is WsConnectionState.Error -> "Error: ${connectionState.message}"
        WsConnectionState.Disconnected -> "Disconnected"
    }

private fun formatDateTime(epochMs: Long): String {
    if (epochMs <= 0L) return "Unknown"
    val formatter = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm", Locale.getDefault())
        .withZone(ZoneId.systemDefault())
    return formatter.format(Instant.ofEpochMilli(epochMs))
}

private fun isExpiringSoon(expiresAtMs: Long): Boolean {
    if (expiresAtMs <= 0L) return false
    val fourteenDaysMs = 14L * 86_400_000L
    return (expiresAtMs - System.currentTimeMillis()) <= fourteenDaysMs
}

private fun openVoiceInputSettings(context: Context) {
    openSettingsAction(context, Settings.ACTION_VOICE_INPUT_SETTINGS)
}

private fun openSettingsAction(context: Context, action: String) {
    val intent = Intent(action).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    try {
        context.startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        context.startActivity(
            Intent(Settings.ACTION_SETTINGS).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            },
        )
    }
}

private fun openNotificationPromotionSettings(context: Context) {
    if (Build.VERSION.SDK_INT >= 36) {
        val promotionIntent = Intent(Settings.ACTION_APP_NOTIFICATION_PROMOTION_SETTINGS).apply {
            putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            context.startActivity(promotionIntent)
            return
        } catch (_: ActivityNotFoundException) {
            // Fall through to app notification settings.
        }
    }
    val fallbackIntent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).apply {
        putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    try {
        context.startActivity(fallbackIntent)
    } catch (_: ActivityNotFoundException) {
        openSettingsAction(context, Settings.ACTION_SETTINGS)
    }
}

// Android offers "Allow restricted settings" only after it has refused the switch once.
private const val RESTRICTED_SETTINGS_HELP =
    "Installed from a file, so Android restricts this setting. If the switch is refused, go to " +
        "Settings → Apps → Hey Computer → ⋮ → Allow restricted settings, then try again."

private fun isInstalledFromFile(context: Context): Boolean {
    val source = context.packageManager.getInstallSourceInfo(context.packageName).packageSource
    return source == PackageInstaller.PACKAGE_SOURCE_LOCAL_FILE ||
        source == PackageInstaller.PACKAGE_SOURCE_DOWNLOADED_FILE
}

private fun openWriteSettings(context: Context) {
    openAppSettings(context, Settings.ACTION_MANAGE_WRITE_SETTINGS)
}

private fun openAppInfo(context: Context) {
    openAppSettings(context, Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
}

private fun openAppSettings(context: Context, action: String) {
    val intent = Intent(
        action,
        Uri.parse("package:${context.packageName}"),
    ).apply {
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    try {
        context.startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        openSettingsAction(context, Settings.ACTION_SETTINGS)
    }
}
