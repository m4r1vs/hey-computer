package io.github.m4r1vs.heycomputer.ui.main

import io.github.m4r1vs.heycomputer.control.PhonePermissionsStatus
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.ui.components.SharedCopy
import io.github.m4r1vs.heycomputer.update.UpdateStatus

/** What Hey Computer needs of a phone, in the order in which it matters. */
internal enum class SetupCheckId(val title: String) {
    SERVER("Server Connection"),
    MICROPHONE("Microphone Permission"),
    ASSISTANT("Default Digital Assistant"),
    NOTIFICATIONS("Notifications"),
    ACCESSIBILITY("Accessibility Service"),
    LIVE_UPDATES("Live Updates"),
    SPEECH_MODEL("On-Device Speech Model"),
    CLOCK("Clock & Alarms"),
    NOTIFICATION_ACCESS("Notification Access"),
    DO_NOT_DISTURB("Do Not Disturb Access"),
    SYSTEM_SETTINGS("Modify System Settings"),
    APP_INSTALLS("Install Unknown Apps"),
}

/** [CHECKING] is no answer yet, so it changes nothing that was known before. */
internal enum class CheckResult { PASSED, OPEN, CHECKING }

/**
 * @property action the label of the one button that an open check has, or null if nothing helps.
 * @property settings where Android keeps the setting, also once the check has passed.
 * @property isRestricted whether Android may refuse the switch, as the app was installed from a file.
 */
internal data class SetupCheck(
    val id: SetupCheckId,
    val result: CheckResult,
    val status: String,
    val action: String? = null,
    val settings: SettingsPage? = null,
    val isRestricted: Boolean = false,
)

/**
 * @property isConnectionOverdue whether the connection is missing for longer than a reconnect takes.
 * @property startingServices those that are switched on, but that Android has not started yet.
 */
internal data class SetupFacts(
    val connection: WsConnectionState,
    val isConnectionOverdue: Boolean,
    val hasMicrophone: Boolean,
    val isDefaultAssistant: Boolean,
    val permissions: PhonePermissionsStatus,
    val startingServices: Set<SetupCheckId>,
    val speech: SpeechSupportStatus?,
    val speechLanguages: List<String>,
    val hasAppUpdates: Boolean,
    val isInstalledFromFile: Boolean,
)

internal fun setupChecks(facts: SetupFacts): List<SetupCheck> = buildList {
    val permissions = facts.permissions
    add(
        SetupCheck(
            SetupCheckId.SERVER,
            result = when {
                facts.connection is WsConnectionState.Connected -> CheckResult.PASSED
                facts.isConnectionOverdue || facts.connection == WsConnectionState.Revoked -> CheckResult.OPEN
                else -> CheckResult.CHECKING
            },
            status = connectionLabel(facts.connection),
            action = "Test",
        ),
    )
    add(
        check(
            SetupCheckId.MICROPHONE, facts.hasMicrophone,
            passed = "Granted", open = "Needed for voice input", action = "Grant", SettingsPage.APP_INFO,
        ),
    )
    add(
        check(
            SetupCheckId.ASSISTANT, facts.isDefaultAssistant,
            passed = "Hey Computer is active",
            open = "Needed to launch it from the side button or corner swipe",
            action = "Set", SettingsPage.ASSISTANT,
        ),
    )
    add(
        check(
            SetupCheckId.NOTIFICATIONS, permissions.notificationsGranted,
            passed = "Granted", open = "Needed for background & scheduled alerts",
            action = "Grant", SettingsPage.APP_NOTIFICATIONS,
        ),
    )
    add(
        check(
            SetupCheckId.ACCESSIBILITY, permissions.accessibilityEnabled,
            passed = "Active (UI, Stopwatch & Screenshots)",
            open = "Off — needed for Stopwatch & UI automation",
            action = "Turn on", SettingsPage.ACCESSIBILITY,
        ).copy(isRestricted = facts.isInstalledFromFile),
    )
    add(
        check(
            SetupCheckId.LIVE_UPDATES, permissions.promotedNotificationsAllowed,
            passed = "Allowed", open = "Enable for live progress on the lock screen and status bar",
            action = "Allow", SettingsPage.LIVE_UPDATES,
        ),
    )
    add(speechCheck(facts.speech, facts.speechLanguages))
    add(
        SetupCheck(
            SetupCheckId.CLOCK,
            if (permissions.clockReady) CheckResult.PASSED else CheckResult.OPEN,
            if (permissions.clockReady) "Ready" else "No clock app resolved",
        ),
    )
    add(
        check(
            SetupCheckId.NOTIFICATION_ACCESS, permissions.notificationListenerEnabled,
            passed = "Active", open = "Off — needed for notifications & media control",
            action = "Turn on", SettingsPage.NOTIFICATION_ACCESS,
        ).copy(isRestricted = facts.isInstalledFromFile),
    )
    add(
        check(
            SetupCheckId.DO_NOT_DISTURB, permissions.dndAccessGranted,
            passed = "Granted", open = "Needed for DND & silent ringer",
            action = "Grant", SettingsPage.DO_NOT_DISTURB,
        ),
    )
    add(
        check(
            SetupCheckId.SYSTEM_SETTINGS, permissions.writeSettingsGranted,
            passed = "Granted", open = "Needed for brightness & screen timeout",
            action = "Grant", SettingsPage.SYSTEM_SETTINGS,
        ),
    )
    if (facts.hasAppUpdates) {
        add(
            check(
                SetupCheckId.APP_INSTALLS, permissions.packageInstallsAllowed,
                passed = "Allowed", open = "Needed for this app to update itself",
                action = "Allow", SettingsPage.APP_INSTALLS,
            ),
        )
    }
}.map { if (it.id in facts.startingServices) it.copy(result = CheckResult.CHECKING) else it }

private fun check(
    id: SetupCheckId,
    hasPassed: Boolean,
    passed: String,
    open: String,
    action: String,
    settings: SettingsPage,
) = SetupCheck(
    id = id,
    result = if (hasPassed) CheckResult.PASSED else CheckResult.OPEN,
    status = if (hasPassed) passed else open,
    action = action,
    settings = settings,
)

private fun speechCheck(support: SpeechSupportStatus?, languages: List<String>) = SetupCheck(
    SetupCheckId.SPEECH_MODEL,
    result = when {
        support == null -> CheckResult.CHECKING
        !support.available -> CheckResult.OPEN
        support.missingLanguages.isNotEmpty() -> CheckResult.OPEN
        support.readyLanguages.isNotEmpty() -> CheckResult.PASSED
        support.resolvedLanguageTag != null && !support.needsDownload -> CheckResult.PASSED
        else -> CheckResult.OPEN
    },
    status = speechStatus(support, languages),
    action = if (support?.available == false) null else "Download",
)

/** [languages] are the ones set in the app, for a phone that cannot list what it has. */
internal fun speechStatus(support: SpeechSupportStatus?, languages: List<String>): String {
    if (support == null) return "Checking on-device support…"
    val configured = support.configuredLanguages.ifEmpty { languages }.joinToString(", ")
    val ready = support.readyLanguages.joinToString(", ")
    val missing = support.missingLanguages.joinToString(", ")
    return when {
        !support.available -> "Unavailable on this device"
        ready.isNotEmpty() && missing.isEmpty() -> "Ready ($ready)"
        ready.isNotEmpty() -> "Partial: $ready ready — download $missing"
        missing.isNotEmpty() -> "Download needed ($missing)"
        support.resolvedLanguageTag != null && !support.needsDownload -> "Ready (${support.resolvedLanguageTag})"
        !support.canCheckSupport -> "Support list unavailable (will try $configured)"
        else -> "Download needed ($configured)"
    }
}

/** The models that the recognizer reports besides [speechStatus], or null. */
internal fun speechDetail(support: SpeechSupportStatus?): String? {
    if (support == null) return null
    return listOfNotNull(
        when {
            support.installedLanguages.isNotEmpty() -> "Installed: ${support.installedLanguages.joinToString(", ")}"
            support.canCheckSupport -> "Installed: none reported"
            else -> null
        },
        support.pendingLanguages.takeIf { it.isNotEmpty() }?.let { "Pending: ${it.joinToString(", ")}" },
    ).joinToString("\n").ifBlank { null }
}

/** The models that the download button gets: what is missing, or else all of what is set. */
internal fun speechDownloads(support: SpeechSupportStatus?, languages: List<String>): List<String> =
    support?.missingLanguages?.ifEmpty { null }
        ?: support?.configuredLanguages?.ifEmpty { null }
        ?: languages

internal fun connectionLabel(connection: WsConnectionState): String {
    val status = SharedCopy.shared.status
    return when (connection) {
        is WsConnectionState.Connected -> status.connected
        WsConnectionState.Connecting -> status.connecting
        WsConnectionState.Revoked -> status.revoked
        is WsConnectionState.Error -> "${status.error}: ${connection.message}"
        WsConnectionState.Disconnected -> status.offline
    }
}

/** @property percent of a running download. */
internal data class UpdateLine(
    val title: String,
    val detail: String? = null,
    val isError: Boolean = false,
    val percent: Int? = null,
    val canUpdate: Boolean = true,
)

internal fun updateLine(status: UpdateStatus): UpdateLine = when (status) {
    UpdateStatus.Unknown -> UpdateLine("Not checked yet")
    UpdateStatus.Checking -> UpdateLine("Checking…", canUpdate = false)
    UpdateStatus.UpToDate -> UpdateLine("Up to date")
    UpdateStatus.NotOffered -> UpdateLine("The server publishes no app")
    UpdateStatus.NotAllowed -> UpdateLine("Update available", "Allow installs first")
    is UpdateStatus.Downloading ->
        UpdateLine("Downloading: ${status.percent}%", percent = status.percent, canUpdate = false)
    UpdateStatus.Waiting -> UpdateLine("Update ready", "Installs while the screen is off")
    UpdateStatus.Installing -> UpdateLine("Installing…", "The app closes for it", canUpdate = false)
    UpdateStatus.NeedsConfirmation -> UpdateLine("Update ready", "Android wants you to confirm it")
    is UpdateStatus.Failed -> UpdateLine("Update failed", status.message, isError = true)
}

/** A certificate renews itself long before this, so by then something is wrong. */
internal fun isExpiringSoon(expiresAtMs: Long, nowMs: Long): Boolean =
    expiresAtMs > 0L && expiresAtMs - nowMs <= EXPIRY_WARNING_MS

private const val EXPIRY_WARNING_MS = 14L * 86_400_000L
