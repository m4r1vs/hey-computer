package io.github.m4r1vs.heycomputer.ui.main

import android.provider.Settings
import io.github.m4r1vs.heycomputer.control.PhonePermissionsStatus
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.stt.SpeechSupportStatus
import io.github.m4r1vs.heycomputer.update.UpdateStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SetupChecksTest {

    @Test
    fun aReadyPhonePassesEveryCheck() {
        val checks = setupChecks(facts(isReady = true))

        assertEquals(SetupCheckId.entries, checks.map { it.id })
        assertTrue(checks.all { it.result == CheckResult.PASSED })
    }

    @Test
    fun aNewPhoneFailsEveryCheck() {
        val checks = setupChecks(
            facts(isReady = false).copy(connection = WsConnectionState.Disconnected, isConnectionOverdue = true),
        )

        assertTrue(checks.all { it.result == CheckResult.OPEN })
        // Nothing on the page can install a clock app.
        assertEquals(listOf(SetupCheckId.CLOCK), checks.filter { it.action == null }.map { it.id })
    }

    @Test
    fun aMissingConnectionCountsOnlyOnceItIsOverdue() {
        for (connection in listOf(
            WsConnectionState.Connecting,
            WsConnectionState.Disconnected,
            WsConnectionState.Error("Timed out"),
        )) {
            val facts = facts().copy(connection = connection)
            assertEquals(CheckResult.CHECKING, setupChecks(facts)[SetupCheckId.SERVER].result)
            assertEquals(
                CheckResult.OPEN,
                setupChecks(facts.copy(isConnectionOverdue = true))[SetupCheckId.SERVER].result,
            )
        }
        val revoked = setupChecks(facts().copy(connection = WsConnectionState.Revoked))
        assertEquals(CheckResult.OPEN, revoked[SetupCheckId.SERVER].result)
    }

    @Test
    fun aConnectionErrorSaysWhatIsWrong() {
        val checks = setupChecks(facts().copy(connection = WsConnectionState.Error("Timed out")))
        assertEquals("Error: Timed out", checks[SetupCheckId.SERVER].status)
    }

    @Test
    fun everyCheckOpensItsPageOfTheSettings() {
        val actions = setupChecks(facts()).associate { it.id to it.settings?.action }

        assertEquals(
            mapOf(
                SetupCheckId.SERVER to null,
                SetupCheckId.MICROPHONE to Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                SetupCheckId.ASSISTANT to Settings.ACTION_VOICE_INPUT_SETTINGS,
                SetupCheckId.NOTIFICATIONS to Settings.ACTION_APP_NOTIFICATION_SETTINGS,
                SetupCheckId.ACCESSIBILITY to Settings.ACTION_ACCESSIBILITY_SETTINGS,
                SetupCheckId.LIVE_UPDATES to Settings.ACTION_APP_NOTIFICATION_PROMOTION_SETTINGS,
                SetupCheckId.SPEECH_MODEL to null,
                SetupCheckId.CLOCK to null,
                SetupCheckId.NOTIFICATION_ACCESS to Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS,
                SetupCheckId.DO_NOT_DISTURB to Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS,
                SetupCheckId.SYSTEM_SETTINGS to Settings.ACTION_MANAGE_WRITE_SETTINGS,
                SetupCheckId.APP_INSTALLS to Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
            ),
            actions,
        )
    }

    @Test
    fun liveUpdatesFallBackToTheNotificationsOfTheApp() {
        assertFalse(SettingsPage.LIVE_UPDATES.isOffered(sdk = 35))
        assertTrue(SettingsPage.LIVE_UPDATES.isOffered(sdk = 36))
        assertEquals(SettingsPage.APP_NOTIFICATIONS, SettingsPage.LIVE_UPDATES.fallback)
        assertTrue((SettingsPage.entries - SettingsPage.LIVE_UPDATES).all { it.isOffered(sdk = 33) })
    }

    @Test
    fun onlyTheTwoRestrictedSettingsOfAFileInstallAreMarked() {
        val restricted = setupChecks(facts().copy(isInstalledFromFile = true)).filter { it.isRestricted }

        assertEquals(listOf(SetupCheckId.ACCESSIBILITY, SetupCheckId.NOTIFICATION_ACCESS), restricted.map { it.id })
        assertTrue(setupChecks(facts()).none { it.isRestricted })
    }

    @Test
    fun aServiceThatIsStartingIsNoOpenCheck() {
        val starting = setOf(SetupCheckId.ACCESSIBILITY)
        val checks = setupChecks(facts(isReady = false).copy(startingServices = starting))

        assertEquals(CheckResult.CHECKING, checks[SetupCheckId.ACCESSIBILITY].result)
        assertEquals(CheckResult.OPEN, checks[SetupCheckId.NOTIFICATION_ACCESS].result)
    }

    @Test
    fun aBuildWithoutUpdatesDoesNotAskToInstallApps() {
        val checks = setupChecks(facts().copy(hasAppUpdates = false))
        assertTrue(checks.none { it.id == SetupCheckId.APP_INSTALLS })
    }

    @Test
    fun speechFollowsTheModels() {
        fun result(speech: SpeechSupportStatus?) =
            setupChecks(facts().copy(speech = speech))[SetupCheckId.SPEECH_MODEL].let { it.result to it.status }

        assertEquals(CheckResult.CHECKING to "Checking on-device support…", result(null))
        assertEquals(CheckResult.PASSED to "Ready (en-US, de-DE)", result(SPEECH))
        assertEquals(
            CheckResult.OPEN to "Partial: en-US ready — download de-DE",
            result(SPEECH.copy(readyLanguages = listOf("en-US"), missingLanguages = listOf("de-DE"))),
        )
        assertEquals(
            CheckResult.OPEN to "Download needed (de-DE)",
            result(SPEECH.copy(readyLanguages = emptyList(), missingLanguages = listOf("de-DE"))),
        )
        val noLists = SPEECH.copy(readyLanguages = emptyList(), canCheckSupport = false)
        assertEquals(CheckResult.PASSED to "Ready (en-US)", result(noLists))
        assertEquals(
            CheckResult.OPEN to "Support list unavailable (will try en-US, de-DE)",
            result(noLists.copy(resolvedLanguageTag = null)),
        )
        assertEquals(
            CheckResult.OPEN to "Download needed (en-US, de-DE)",
            result(noLists.copy(canCheckSupport = true, needsDownload = true)),
        )
    }

    @Test
    fun aPhoneWithoutSpeechRecognitionHasNothingToDownload() {
        val check = setupChecks(facts().copy(speech = SPEECH.copy(available = false)))[SetupCheckId.SPEECH_MODEL]

        assertEquals(CheckResult.OPEN, check.result)
        assertEquals("Unavailable on this device", check.status)
        assertNull(check.action)
    }

    @Test
    fun speechDetailListsWhatTheRecognizerReports() {
        assertNull(speechDetail(null))
        assertEquals("Installed: en-US, de-DE", speechDetail(SPEECH))
        assertEquals(
            "Installed: none reported\nPending: de-DE",
            speechDetail(
                SPEECH.copy(
                    installedLanguages = emptyList(),
                    pendingLanguages = listOf("de-DE"),
                ),
            ),
        )
        assertNull(speechDetail(SPEECH.copy(installedLanguages = emptyList(), canCheckSupport = false)))
    }

    @Test
    fun aDownloadGetsWhatIsMissingOrElseAllThatIsSet() {
        val set = listOf("fr-FR")
        assertEquals(set, speechDownloads(null, set))
        assertEquals(set, speechDownloads(SPEECH.copy(configuredLanguages = emptyList()), set))
        assertEquals(listOf("en-US", "de-DE"), speechDownloads(SPEECH, set))
        assertEquals(listOf("de-DE"), speechDownloads(SPEECH.copy(missingLanguages = listOf("de-DE")), set))
    }

    @Test
    fun anUpdateThatRunsCannotBeStartedAgain() {
        val running = listOf(UpdateStatus.Checking, UpdateStatus.Downloading(42), UpdateStatus.Installing)
        val others = listOf(
            UpdateStatus.Unknown, UpdateStatus.UpToDate, UpdateStatus.NotOffered, UpdateStatus.NotAllowed,
            UpdateStatus.Waiting, UpdateStatus.NeedsConfirmation, UpdateStatus.Failed("No space"),
        )
        assertTrue(running.none { updateLine(it).canUpdate })
        assertTrue(others.all { updateLine(it).canUpdate })
        assertEquals(42, updateLine(UpdateStatus.Downloading(42)).percent)
        assertEquals(
            UpdateLine("Update failed", "No space", isError = true),
            updateLine(UpdateStatus.Failed("No space")),
        )
    }

    @Test
    fun aCertificateWarnsForItsLastTwoWeeks() {
        val day = 86_400_000L
        val now = 1_000 * day
        assertFalse(isExpiringSoon(expiresAtMs = 0L, nowMs = now))
        assertFalse(isExpiringSoon(expiresAtMs = now + 15 * day, nowMs = now))
        assertTrue(isExpiringSoon(expiresAtMs = now + 14 * day, nowMs = now))
        assertTrue(isExpiringSoon(expiresAtMs = now - day, nowMs = now))
    }

    private operator fun List<SetupCheck>.get(id: SetupCheckId) = single { it.id == id }
}

internal val SPEECH = SpeechSupportStatus(
    available = true,
    installedLanguages = listOf("en-US", "de-DE"),
    supportedLanguages = listOf("en-US", "de-DE"),
    pendingLanguages = emptyList(),
    resolvedLanguageTag = "en-US",
    needsDownload = false,
    configuredLanguages = listOf("en-US", "de-DE"),
    readyLanguages = listOf("en-US", "de-DE"),
)

private fun facts(isReady: Boolean = true) = SetupFacts(
    connection = WsConnectionState.Connected("test", null),
    isConnectionOverdue = false,
    hasMicrophone = isReady,
    isDefaultAssistant = isReady,
    permissions = PhonePermissionsStatus(
        clockReady = isReady,
        accessibilityEnabled = isReady,
        notificationListenerEnabled = isReady,
        dndAccessGranted = isReady,
        writeSettingsGranted = isReady,
        isKeyguardLocked = false,
        notificationsGranted = isReady,
        promotedNotificationsAllowed = isReady,
        packageInstallsAllowed = isReady,
    ),
    startingServices = emptySet(),
    speech = if (isReady) SPEECH else SPEECH.copy(missingLanguages = listOf("de-DE")),
    speechLanguages = listOf("en-US", "de-DE"),
    hasAppUpdates = true,
    isInstalledFromFile = false,
)
