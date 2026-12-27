package io.github.m4r1vs.heycomputer.ui.main

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.NotificationManagerCompat
import io.github.m4r1vs.heycomputer.control.PhonePermissionsStatus

/**
 * A page of Android's settings.
 *
 * @property action the intent that opens it.
 * @property target how the intent names this app.
 */
internal enum class SettingsPage(val action: String, val target: Target = Target.NONE) {
    ASSISTANT(Settings.ACTION_VOICE_INPUT_SETTINGS),
    ACCESSIBILITY(Settings.ACTION_ACCESSIBILITY_SETTINGS),
    NOTIFICATION_ACCESS(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS),
    DO_NOT_DISTURB(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS),
    LIVE_UPDATES(Settings.ACTION_APP_NOTIFICATION_PROMOTION_SETTINGS, Target.EXTRA),
    APP_NOTIFICATIONS(Settings.ACTION_APP_NOTIFICATION_SETTINGS, Target.EXTRA),
    SYSTEM_SETTINGS(Settings.ACTION_MANAGE_WRITE_SETTINGS, Target.DATA),
    APP_INSTALLS(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Target.DATA),
    APP_INFO(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Target.DATA),
    ;

    enum class Target { NONE, EXTRA, DATA }

    /** What to open instead on a phone without this page; null is the front page of the settings. */
    val fallback: SettingsPage? get() = if (this == LIVE_UPDATES) APP_NOTIFICATIONS else null

    fun isOffered(sdk: Int): Boolean = this != LIVE_UPDATES || sdk >= Build.VERSION_CODES.BAKLAVA
}

internal fun openSettings(context: Context, page: SettingsPage) {
    var next: SettingsPage? = page
    while (next != null) {
        if (next.isOffered(Build.VERSION.SDK_INT) && open(context, next.intent(context.packageName))) return
        next = next.fallback
    }
    open(context, Intent(Settings.ACTION_SETTINGS))
}

private fun SettingsPage.intent(packageName: String): Intent = when (target) {
    SettingsPage.Target.NONE -> Intent(action)
    SettingsPage.Target.EXTRA -> Intent(action).putExtra(Settings.EXTRA_APP_PACKAGE, packageName)
    SettingsPage.Target.DATA -> Intent(action, Uri.parse("package:$packageName"))
}

private fun open(context: Context, intent: Intent): Boolean = try {
    context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    true
} catch (_: ActivityNotFoundException) {
    false
}

/** Android restricts some settings of an app that came from a file and not from a store. */
internal fun isInstalledFromFile(context: Context): Boolean {
    val source = context.packageManager.getInstallSourceInfo(context.packageName).packageSource
    return source == PackageInstaller.PACKAGE_SOURCE_LOCAL_FILE ||
        source == PackageInstaller.PACKAGE_SOURCE_DOWNLOADED_FILE
}

/** The services that are switched on in the settings, but that Android has not started, or not yet. */
internal fun startingServices(context: Context, permissions: PhonePermissionsStatus): Set<SetupCheckId> = buildSet {
    val packageName = context.packageName
    if (!permissions.accessibilityEnabled) {
        val enabled = Settings.Secure.getString(context.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
        if (enabled.orEmpty().split(':').any { it.startsWith("$packageName/") }) add(SetupCheckId.ACCESSIBILITY)
    }
    if (
        !permissions.notificationListenerEnabled &&
        packageName in NotificationManagerCompat.getEnabledListenerPackages(context)
    ) {
        add(SetupCheckId.NOTIFICATION_ACCESS)
    }
}
