package io.github.m4r1vs.heycomputer.ui.lab

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccessibilityNew
import androidx.compose.material.icons.rounded.Alarm
import androidx.compose.material.icons.rounded.DoNotDisturbOn
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.InstallMobile
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MarkChatUnread
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.Security
import androidx.compose.material.icons.rounded.SettingsVoice
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.vector.ImageVector
import kotlinx.coroutines.delay

internal enum class CheckPhase { OPEN, WORKING, CONFIRMED, PASSED }

@Stable
internal class SetupCheck(
    val title: String,
    val icon: ImageVector,
    val passed: String,
    val open: String,
    val action: String,
    val hasSettings: Boolean = true,
) {
    var phase by mutableStateOf(CheckPhase.PASSED)

    /** Android has refused the switch once, and only from then on offers to lift the restriction. */
    var isRefused by mutableStateOf(false)
}

/** Made-up state behind the page. The grants, the pairing and the server calls are delays. */
@Stable
internal class SetupModel(state: String) {
    private val accessibility = SetupCheck(
        "Accessibility Service", Icons.Rounded.AccessibilityNew,
        "Active (UI, Stopwatch & Screenshots)", "Off — needed for Stopwatch & UI automation", "Turn on",
    )
    private val assistant = SetupCheck(
        "Default Digital Assistant", Icons.Rounded.SettingsVoice,
        "Hey Computer is active", "Needed to launch it from the side button or corner swipe", "Set",
    )
    private val notifications = SetupCheck(
        "Notifications", Icons.Rounded.Notifications,
        "Granted", "Needed for background & scheduled alerts", "Grant",
    )

    /** In the order in which they matter. */
    private val all = listOf(
        SetupCheck("Server Connection", Icons.Rounded.Security, "Connected", "Not enrolled", "", hasSettings = false),
        SetupCheck("Microphone Permission", Icons.Rounded.Mic, "Granted", "Needed for voice input", "Grant"),
        assistant,
        notifications,
        accessibility,
        SetupCheck(
            "Live Updates", Icons.Rounded.NotificationsActive,
            "Allowed", "Enable for live progress on the lock screen and status bar", "Allow",
        ),
        SetupCheck(
            "On-Device Speech Model", Icons.Rounded.Download,
            "Ready (en-US, de-DE)", "Download needed (en-US, de-DE)", "Download",
        ),
        SetupCheck("Clock & Alarms", Icons.Rounded.Alarm, "Ready", "No clock app resolved", "", hasSettings = false),
        SetupCheck(
            "Notification Access", Icons.Rounded.MarkChatUnread,
            "Active", "Off — needed for notifications & media control", "Turn on",
        ),
        SetupCheck(
            "Do Not Disturb Access", Icons.Rounded.DoNotDisturbOn,
            "Granted", "Needed for DND & silent ringer", "Grant",
        ),
        SetupCheck(
            "Modify System Settings", Icons.Rounded.Tune,
            "Granted", "Needed for brightness & screen timeout", "Grant",
        ),
        SetupCheck(
            "Install Unknown Apps", Icons.Rounded.InstallMobile,
            "Allowed", "Needed for this app to update itself", "Allow",
        ),
    )

    /** The latest one first, so that a check lands right under the group's header. */
    private val finished = mutableStateListOf<SetupCheck>()

    var isPaired by mutableStateOf(state != "new")
        private set
    var isPairing by mutableStateOf(false)
        private set

    val checkCount get() = all.size
    val openChecks get() = all.filter { it.phase != CheckPhase.PASSED }
    val passedChecks: List<SetupCheck> get() = finished

    init {
        val open = when (state) {
            "ready" -> emptyList()
            "refused" -> listOf(accessibility.apply { isRefused = true })
            else -> listOf(assistant, notifications, accessibility)
        }
        open.forEach { it.phase = CheckPhase.OPEN }
        finished += all - open.toSet()
    }

    suspend fun fix(check: SetupCheck, onConfirmed: () -> Unit) {
        if (check.phase != CheckPhase.OPEN) return
        check.phase = CheckPhase.WORKING
        delay(GRANT_MS)
        check.phase = CheckPhase.CONFIRMED
        onConfirmed()
        delay(CONFIRMED_MS)
        check.phase = CheckPhase.PASSED
        finished.add(0, check)
    }

    suspend fun pair() {
        if (isPairing) return
        isPairing = true
        delay(PAIRING_MS)
        isPairing = false
        isPaired = true
    }

    fun unenroll() {
        isPaired = false
    }

    private companion object {
        const val GRANT_MS = 750L

        /** Long enough to read the result where the button was. */
        const val CONFIRMED_MS = 550L
        const val PAIRING_MS = 1_300L
    }
}
