package io.github.m4r1vs.heycomputer.control

import android.Manifest
import android.app.KeyguardManager
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.media.AudioManager
import android.media.session.PlaybackState
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.provider.AlarmClock
import android.provider.CalendarContract
import android.provider.Settings
import android.view.KeyEvent
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

data class PhonePermissionsStatus(
    val clockReady: Boolean,
    val accessibilityEnabled: Boolean,
    val notificationListenerEnabled: Boolean,
    val dndAccessGranted: Boolean,
    val writeSettingsGranted: Boolean,
    val isKeyguardLocked: Boolean,
    val notificationsGranted: Boolean = false,
    val promotedNotificationsAllowed: Boolean = false,
    val packageInstallsAllowed: Boolean = false,
)

class DeviceControlExecutor(
    private val appContext: Context,
    private val activeOverlayContextProvider: () -> Context? = { null },
) {
    private val cameraManager: CameraManager? = appContext.getSystemService(CameraManager::class.java)
    private val audioManager: AudioManager? = appContext.getSystemService(AudioManager::class.java)
    private val notificationManager: NotificationManager? =
        appContext.getSystemService(NotificationManager::class.java)
    private val keyguardManager: KeyguardManager? = appContext.getSystemService(KeyguardManager::class.java)
    private val powerManager: PowerManager? = appContext.getSystemService(PowerManager::class.java)
    private val connectivityManager: ConnectivityManager? =
        appContext.getSystemService(ConnectivityManager::class.java)
    private val clipboardManager: ClipboardManager? = appContext.getSystemService(ClipboardManager::class.java)

    @Volatile
    private var torchEnabled: Boolean = false

    @Volatile
    private var torchCameraId: String? = null

    init {
        torchCameraId = resolveFlashCameraId()
        runCatching {
            cameraManager?.registerTorchCallback(
                object : CameraManager.TorchCallback() {
                    override fun onTorchModeChanged(cameraId: String, enabled: Boolean) {
                        if (torchCameraId == null || cameraId == torchCameraId) {
                            torchCameraId = cameraId
                            torchEnabled = enabled
                        }
                    }

                    override fun onTorchModeUnavailable(cameraId: String) {
                        if (cameraId == torchCameraId) {
                            torchEnabled = false
                        }
                    }
                },
                Handler(Looper.getMainLooper()),
            )
        }
    }

    private fun resolveLaunchContext(): Context =
        activeOverlayContextProvider() ?: HarnessAccessibilityService.instance ?: appContext

    fun permissionsStatus(): PhonePermissionsStatus {
        val clockReady = runCatching {
            appContext.packageManager.resolveActivity(
                Intent(AlarmClock.ACTION_SET_TIMER),
                PackageManager.ResolveInfoFlags.of(0),
            ) != null
        }.getOrDefault(false)

        val notificationManagerCompat = NotificationManagerCompat.from(appContext)
        val notificationsGranted = try {
            ContextCompat.checkSelfPermission(
                appContext,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED &&
                notificationManagerCompat.areNotificationsEnabled()
        } catch (_: Throwable) {
            false
        }
        val promotedNotificationsAllowed = try {
            notificationManagerCompat.canPostPromotedNotifications()
        } catch (_: Throwable) {
            false
        }

        return PhonePermissionsStatus(
            clockReady = clockReady,
            accessibilityEnabled = HarnessAccessibilityService.isConnected.value,
            notificationListenerEnabled = HeyComputerNotificationListenerService.isConnected.value,
            dndAccessGranted = notificationManager?.isNotificationPolicyAccessGranted == true,
            writeSettingsGranted = Settings.System.canWrite(appContext),
            isKeyguardLocked = keyguardManager?.isKeyguardLocked == true,
            notificationsGranted = notificationsGranted,
            promotedNotificationsAllowed = promotedNotificationsAllowed,
            packageInstallsAllowed = appContext.packageManager.canRequestPackageInstalls(),
        )
    }

    fun getState(): JsonObject {
        val perms = permissionsStatus()
        val (batteryPercent, isCharging) = readBatteryState()
        val networkType = readNetworkType()
        val (brightnessRaw, brightnessAuto) = readBrightnessState()
        val timeoutSeconds = readScreenTimeoutSeconds()

        return buildJsonObject {
            putJsonObject("battery") {
                put("percent", batteryPercent)
                put("charging", isCharging)
            }
            put("network_type", networkType)
            putJsonObject("volumes") {
                put("media", readStreamVolumeJson(AudioManager.STREAM_MUSIC))
                put("ring", readStreamVolumeJson(AudioManager.STREAM_RING))
                put("alarm", readStreamVolumeJson(AudioManager.STREAM_ALARM))
                put("notification", readStreamVolumeJson(AudioManager.STREAM_NOTIFICATION))
                put("call", readStreamVolumeJson(AudioManager.STREAM_VOICE_CALL))
            }
            put("ringer_mode", readRingerMode())
            put("dnd_mode", readDndMode())
            putJsonObject("screen") {
                put("brightness_raw", brightnessRaw)
                put("brightness_percent", brightnessRaw?.let { ((it / 255.0) * 100.0).roundToInt().coerceIn(0, 100) })
                put("brightness_auto", brightnessAuto)
                put("timeout_seconds", timeoutSeconds)
                put("interactive", powerManager?.isInteractive)
                put("locked", perms.isKeyguardLocked)
            }
            put("flashlight_on", torchEnabled)
            put("foreground_package", HarnessAccessibilityService.currentPackageName.value)
            putJsonObject("permissions") {
                put("clock_ready", perms.clockReady)
                put("accessibility_enabled", perms.accessibilityEnabled)
                put("notification_listener_enabled", perms.notificationListenerEnabled)
                put("dnd_access_granted", perms.dndAccessGranted)
                put("write_settings_granted", perms.writeSettingsGranted)
                put("keyguard_locked", perms.isKeyguardLocked)
            }
            putJsonObject("device") {
                put("manufacturer", Build.MANUFACTURER)
                put("model", Build.MODEL)
                put("sdk_int", Build.VERSION.SDK_INT)
                put("locale", Locale.getDefault().toLanguageTag())
            }
        }
    }

    fun setVolume(
        stream: String,
        levelPercent: Int?,
        deltaSteps: Int?,
        mute: Boolean?,
    ): Result<JsonObject> {
        val audio = audioManager ?: return Result.failure(IllegalStateException("AudioManager unavailable"))
        val streamName = stream.trim().lowercase(Locale.ROOT)
        val streamType = when (streamName) {
            "media" -> AudioManager.STREAM_MUSIC
            "ring" -> AudioManager.STREAM_RING
            "alarm" -> AudioManager.STREAM_ALARM
            "notification" -> AudioManager.STREAM_NOTIFICATION
            "call" -> AudioManager.STREAM_VOICE_CALL
            else -> return Result.failure(IllegalArgumentException("Unsupported audio stream: $stream"))
        }

        val maxVolume = audio.getStreamMaxVolume(streamType).coerceAtLeast(1)

        return try {
            when {
                mute != null -> {
                    val direction = if (mute) AudioManager.ADJUST_MUTE else AudioManager.ADJUST_UNMUTE
                    audio.adjustStreamVolume(streamType, direction, 0)
                }

                levelPercent != null -> {
                    val clamped = levelPercent.coerceIn(0, 100)
                    val target = ((clamped / 100.0) * maxVolume).roundToInt().coerceIn(0, maxVolume)
                    audio.setStreamVolume(streamType, target, 0)
                }

                deltaSteps != null -> {
                    val direction = if (deltaSteps >= 0) AudioManager.ADJUST_RAISE else AudioManager.ADJUST_LOWER
                    val steps = abs(deltaSteps).coerceAtMost(maxVolume)
                    repeat(steps) {
                        audio.adjustStreamVolume(streamType, direction, 0)
                    }
                }

                else -> {
                    return Result.failure(
                        IllegalArgumentException("Provide at least one of levelPercent, deltaSteps, or mute"),
                    )
                }
            }

            Result.success(
                buildJsonObject {
                    put("stream", streamName)
                    put("state", readStreamVolumeJson(streamType))
                },
            )
        } catch (e: SecurityException) {
            Result.failure(
                SecurityException("DND policy denied changing volume for $streamName: ${e.message}", e),
            )
        }
    }

    fun setRingerMode(mode: String): Result<JsonObject> {
        val audio = audioManager ?: return Result.failure(IllegalStateException("AudioManager unavailable"))
        val normalized = mode.trim().lowercase(Locale.ROOT)
        val ringerMode = when (normalized) {
            "normal" -> AudioManager.RINGER_MODE_NORMAL
            "vibrate" -> AudioManager.RINGER_MODE_VIBRATE
            "silent" -> {
                if (notificationManager?.isNotificationPolicyAccessGranted != true) {
                    return Result.failure(
                        SecurityException("Notification policy access is required to set silent ringer mode"),
                    )
                }
                AudioManager.RINGER_MODE_SILENT
            }
            else -> return Result.failure(IllegalArgumentException("Unsupported ringer mode: $mode"))
        }

        return try {
            audio.ringerMode = ringerMode
            Result.success(
                buildJsonObject {
                    put("ringer_mode", readRingerMode())
                },
            )
        } catch (e: SecurityException) {
            Result.failure(
                SecurityException("Notification policy access denied changing ringer mode: ${e.message}", e),
            )
        }
    }

    fun mediaControl(command: String): Result<JsonObject> {
        val normalized = command.trim().lowercase(Locale.ROOT)
        if (normalized !in setOf("play", "pause", "toggle", "next", "previous", "stop")) {
            return Result.failure(IllegalArgumentException("Unsupported media command: $command"))
        }

        val controllers = HeyComputerNotificationListenerService.instance
            ?.activeMediaControllers()
            .orEmpty()
        val controller = controllers.firstOrNull {
            it.playbackState?.state == PlaybackState.STATE_PLAYING
        } ?: controllers.firstOrNull()

        if (controller != null) {
            val controls = controller.transportControls
            when (normalized) {
                "play" -> controls.play()
                "pause" -> controls.pause()
                "toggle" -> {
                    if (controller.playbackState?.state == PlaybackState.STATE_PLAYING) {
                        controls.pause()
                    } else {
                        controls.play()
                    }
                }
                "next" -> controls.skipToNext()
                "previous" -> controls.skipToPrevious()
                "stop" -> controls.stop()
            }
            return Result.success(
                buildJsonObject {
                    put("command", normalized)
                    put("via", "media_controller")
                    put("package_name", controller.packageName)
                },
            )
        }

        val audio = audioManager ?: return Result.failure(IllegalStateException("AudioManager unavailable"))
        val keyCode = when (normalized) {
            "play" -> KeyEvent.KEYCODE_MEDIA_PLAY
            "pause" -> KeyEvent.KEYCODE_MEDIA_PAUSE
            "toggle" -> KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE
            "next" -> KeyEvent.KEYCODE_MEDIA_NEXT
            "previous" -> KeyEvent.KEYCODE_MEDIA_PREVIOUS
            "stop" -> KeyEvent.KEYCODE_MEDIA_STOP
            else -> return Result.failure(IllegalArgumentException("Unsupported media command: $command"))
        }
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, keyCode))
        audio.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, keyCode))

        return Result.success(
            buildJsonObject {
                put("command", normalized)
                put("via", "media_key_event")
            },
        )
    }

    fun setDnd(mode: String): Result<JsonObject> {
        val nm = notificationManager
            ?: return Result.failure(IllegalStateException("NotificationManager unavailable"))
        if (!nm.isNotificationPolicyAccessGranted) {
            return Result.failure(
                SecurityException("Notification policy access must be granted to change Do Not Disturb"),
            )
        }

        val normalized = mode.trim().lowercase(Locale.ROOT)
        val filter = when (normalized) {
            "off" -> NotificationManager.INTERRUPTION_FILTER_ALL
            "priority" -> NotificationManager.INTERRUPTION_FILTER_PRIORITY
            "alarms_only" -> NotificationManager.INTERRUPTION_FILTER_ALARMS
            "total_silence" -> NotificationManager.INTERRUPTION_FILTER_NONE
            else -> return Result.failure(IllegalArgumentException("Unsupported DND mode: $mode"))
        }

        nm.setInterruptionFilter(filter)
        return Result.success(
            buildJsonObject {
                put("dnd_mode", readDndMode())
            },
        )
    }

    fun setFlashlight(enabled: Boolean): Result<JsonObject> {
        val cm = cameraManager ?: return Result.failure(IllegalStateException("CameraManager unavailable"))
        val cameraId = torchCameraId ?: resolveFlashCameraId()?.also { torchCameraId = it }
            ?: return Result.failure(IllegalStateException("No camera with flash available on this device"))

        return runCatching {
            cm.setTorchMode(cameraId, enabled)
            torchEnabled = enabled
            buildJsonObject {
                put("flashlight_on", enabled)
                put("camera_id", cameraId)
            }
        }
    }

    fun setBrightness(levelPercent: Int?, auto: Boolean?): Result<JsonObject> {
        if (!Settings.System.canWrite(appContext)) {
            return Result.failure(
                SecurityException("Modify system settings permission is required to change brightness"),
            )
        }
        if (levelPercent == null && auto == null) {
            return Result.failure(IllegalArgumentException("Provide levelPercent or auto"))
        }

        val resolver = appContext.contentResolver
        return runCatching {
            if (auto != null) {
                val mode = if (auto) {
                    Settings.System.SCREEN_BRIGHTNESS_MODE_AUTOMATIC
                } else {
                    Settings.System.SCREEN_BRIGHTNESS_MODE_MANUAL
                }
                Settings.System.putInt(resolver, Settings.System.SCREEN_BRIGHTNESS_MODE, mode)
            }

            if (levelPercent != null) {
                if (auto != true) {
                    Settings.System.putInt(
                        resolver,
                        Settings.System.SCREEN_BRIGHTNESS_MODE,
                        Settings.System.SCREEN_BRIGHTNESS_MODE_MANUAL,
                    )
                }
                val clamped = levelPercent.coerceIn(0, 100)
                val raw = ((clamped / 100.0) * 255.0).roundToInt().coerceIn(0, 255)
                Settings.System.putInt(resolver, Settings.System.SCREEN_BRIGHTNESS, raw)
            }

            val (currentRaw, currentAuto) = readBrightnessState()
            buildJsonObject {
                put("brightness_raw", currentRaw)
                put(
                    "brightness_percent",
                    currentRaw?.let { ((it / 255.0) * 100.0).roundToInt().coerceIn(0, 100) },
                )
                put("brightness_auto", currentAuto)
            }
        }
    }

    fun setScreenTimeout(seconds: Int): Result<JsonObject> {
        if (!Settings.System.canWrite(appContext)) {
            return Result.failure(
                SecurityException("Modify system settings permission is required to change screen timeout"),
            )
        }
        val clampedSeconds = seconds.coerceIn(15, 1_800)
        return runCatching {
            Settings.System.putInt(
                appContext.contentResolver,
                Settings.System.SCREEN_OFF_TIMEOUT,
                clampedSeconds * 1_000,
            )
            buildJsonObject {
                put("timeout_seconds", clampedSeconds)
            }
        }
    }

    fun listApps(query: String? = null, limit: Int = 50): JsonObject {
        val safeLimit = limit.coerceIn(1, 200)
        val apps = queryLaunchableApps(query).take(safeLimit)
        return buildJsonObject {
            put("count", apps.size)
            put(
                "apps",
                buildJsonArray {
                    for ((label, pkg) in apps) {
                        add(
                            buildJsonObject {
                                put("label", label)
                                put("package_name", pkg)
                            },
                        )
                    }
                },
            )
        }
    }

    fun launchApp(packageName: String? = null, appName: String? = null): Result<JsonObject> {
        val targetPackage = when {
            !packageName.isNullOrBlank() -> packageName.trim()
            !appName.isNullOrBlank() -> {
                val needle = appName.trim()
                val allApps = queryLaunchableApps(null)
                val exact = allApps.firstOrNull { (label, pkg) ->
                    label.equals(needle, ignoreCase = true) || pkg.equals(needle, ignoreCase = true)
                }
                val partial = allApps.firstOrNull { (label, pkg) ->
                    label.contains(needle, ignoreCase = true) || pkg.contains(needle, ignoreCase = true)
                }
                (exact ?: partial)?.second
                    ?: return Result.failure(NoSuchElementException("No launchable app found matching '$needle'"))
            }
            else -> return Result.failure(IllegalArgumentException("Provide packageName or appName"))
        }

        val launchIntent = appContext.packageManager.getLaunchIntentForPackage(targetPackage)
            ?: return Result.failure(NoSuchElementException("App is not launchable: $targetPackage"))
        launchIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

        return try {
            resolveLaunchContext().startActivity(launchIntent)
            Result.success(
                buildJsonObject {
                    put("package_name", targetPackage)
                    put("launched", true)
                },
            )
        } catch (e: ActivityNotFoundException) {
            Result.failure(IllegalStateException("Could not launch app $targetPackage", e))
        } catch (e: SecurityException) {
            Result.failure(SecurityException("Permission denied launching $targetPackage: ${e.message}", e))
        } catch (e: RuntimeException) {
            Result.failure(IllegalStateException("Failed to launch $targetPackage: ${e.message}", e))
        }
    }

    fun openIntent(
        action: String,
        uri: String? = null,
        packageName: String? = null,
        mimeType: String? = null,
        extras: Map<String, String>? = null,
    ): Result<JsonObject> {
        val normalizedAction = action.trim().lowercase(Locale.ROOT)
        val resolvedAction = when (normalizedAction) {
            "view" -> Intent.ACTION_VIEW
            "dial" -> Intent.ACTION_DIAL
            "sendto" -> Intent.ACTION_SENDTO
            "settings" -> Settings.ACTION_SETTINGS
            "wifi_settings" -> Settings.ACTION_WIFI_SETTINGS
            "bluetooth_settings" -> Settings.ACTION_BLUETOOTH_SETTINGS
            "dnd_settings" -> Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS
            "insert_event" -> Intent.ACTION_INSERT
            else -> return Result.failure(
                IllegalArgumentException("Unsupported or disallowed intent action: $action"),
            )
        }

        val intent = Intent(resolvedAction).apply {
            val effectiveUri = when {
                !uri.isNullOrBlank() -> Uri.parse(uri.trim())
                normalizedAction == "insert_event" -> CalendarContract.Events.CONTENT_URI
                else -> null
            }
            val effectiveMime = mimeType?.trim()?.takeIf { it.isNotEmpty() }
            when {
                effectiveUri != null && effectiveMime != null -> setDataAndType(effectiveUri, effectiveMime)
                effectiveUri != null -> data = effectiveUri
                effectiveMime != null -> type = effectiveMime
            }
            if (!packageName.isNullOrBlank()) {
                setPackage(packageName.trim())
            }
            extras?.forEach { (key, value) ->
                putExtra(key, value)
            }
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }

        return try {
            resolveLaunchContext().startActivity(intent)
            Result.success(
                buildJsonObject {
                    put("action", normalizedAction)
                    put("resolved_action", resolvedAction)
                    put("uri", uri)
                    put("package_name", packageName)
                },
            )
        } catch (e: ActivityNotFoundException) {
            Result.failure(IllegalStateException("No activity found for intent action '$normalizedAction'", e))
        } catch (e: SecurityException) {
            Result.failure(SecurityException("Permission denied opening '$normalizedAction': ${e.message}", e))
        } catch (e: RuntimeException) {
            Result.failure(IllegalStateException("Failed to open '$normalizedAction': ${e.message}", e))
        }
    }

    fun copyToClipboard(text: String): Result<JsonObject> {
        val cm = clipboardManager
            ?: return Result.failure(IllegalStateException("ClipboardManager unavailable"))
        return runCatching {
            cm.setPrimaryClip(ClipData.newPlainText("Hey Computer", text))
            buildJsonObject {
                put("copied", true)
                put("length", text.length)
            }
        }
    }

    fun openUrl(url: String): Result<JsonObject> {
        val trimmed = url.trim()
        val parsed = runCatching { Uri.parse(trimmed) }.getOrNull()
            ?: return Result.failure(IllegalArgumentException("Invalid URL: $url"))
        val scheme = parsed.scheme?.lowercase(Locale.ROOT)
        if (scheme != "http" && scheme != "https") {
            return Result.failure(IllegalArgumentException("Only http and https URLs are allowed"))
        }
        if (parsed.host.isNullOrBlank()) {
            return Result.failure(IllegalArgumentException("URL must include a host"))
        }

        val intent = Intent(Intent.ACTION_VIEW, parsed).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            resolveLaunchContext().startActivity(intent)
            Result.success(
                buildJsonObject {
                    put("opened", true)
                    put("url", trimmed)
                },
            )
        } catch (e: ActivityNotFoundException) {
            Result.failure(IllegalStateException("No app available to open URL", e))
        } catch (e: SecurityException) {
            Result.failure(SecurityException("Permission denied opening URL: ${e.message}", e))
        } catch (e: RuntimeException) {
            Result.failure(IllegalStateException("Failed to open URL: ${e.message}", e))
        }
    }

    private fun queryLaunchableApps(query: String?): List<Pair<String, String>> {
        val pm = appContext.packageManager
        val intent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val needle = query?.trim()?.takeIf { it.isNotEmpty() }
        val seen = mutableSetOf<String>()
        val results = mutableListOf<Pair<String, String>>()

        val resolved = runCatching {
            pm.queryIntentActivities(intent, PackageManager.ResolveInfoFlags.of(0))
        }.getOrDefault(emptyList())

        for (info in resolved) {
            val pkg = info.activityInfo?.packageName ?: continue
            if (!seen.add(pkg)) continue
            val label = runCatching { info.loadLabel(pm).toString() }.getOrDefault(pkg)
            if (needle == null ||
                label.contains(needle, ignoreCase = true) ||
                pkg.contains(needle, ignoreCase = true)
            ) {
                results.add(label to pkg)
            }
        }
        results.sortWith(compareBy({ it.first.lowercase(Locale.ROOT) }, { it.second }))
        return results
    }

    private fun resolveFlashCameraId(): String? {
        val cm = cameraManager ?: return null
        return runCatching {
            var fallback: String? = null
            for (id in cm.cameraIdList) {
                val chars = cm.getCameraCharacteristics(id)
                val hasFlash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
                if (!hasFlash) continue
                val facing = chars.get(CameraCharacteristics.LENS_FACING)
                if (facing == CameraCharacteristics.LENS_FACING_BACK) {
                    return@runCatching id
                }
                if (fallback == null) {
                    fallback = id
                }
            }
            fallback
        }.getOrNull()
    }

    private fun readBatteryState(): Pair<Int?, Boolean?> {
        val intent = appContext.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            ?: return null to null
        val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
        val percent = if (level >= 0 && scale > 0) {
            ((level * 100f) / scale).roundToInt().coerceIn(0, 100)
        } else {
            null
        }
        val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL
        return percent to charging
    }

    private fun readNetworkType(): String {
        val cm = connectivityManager ?: return "none"
        val network = cm.activeNetwork ?: return "none"
        val caps = cm.getNetworkCapabilities(network) ?: return "none"
        return when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> "vpn"
            else -> "other"
        }
    }

    private fun readStreamVolumeJson(streamType: Int): JsonObject = buildJsonObject {
        val audio = audioManager ?: return@buildJsonObject
        val current = audio.getStreamVolume(streamType)
        val max = audio.getStreamMaxVolume(streamType).coerceAtLeast(1)
        val percent = ((current.toDouble() / max.toDouble()) * 100.0).roundToInt().coerceIn(0, 100)
        put("current", current)
        put("max", max)
        put("percent", percent)
        put("muted", audio.isStreamMute(streamType))
    }

    private fun readRingerMode(): String = when (audioManager?.ringerMode) {
        AudioManager.RINGER_MODE_NORMAL -> "normal"
        AudioManager.RINGER_MODE_VIBRATE -> "vibrate"
        AudioManager.RINGER_MODE_SILENT -> "silent"
        else -> "unknown"
    }

    private fun readDndMode(): String = when (notificationManager?.currentInterruptionFilter) {
        NotificationManager.INTERRUPTION_FILTER_ALL -> "off"
        NotificationManager.INTERRUPTION_FILTER_PRIORITY -> "priority"
        NotificationManager.INTERRUPTION_FILTER_ALARMS -> "alarms_only"
        NotificationManager.INTERRUPTION_FILTER_NONE -> "total_silence"
        else -> "unknown"
    }

    private fun readBrightnessState(): Pair<Int?, Boolean?> {
        val resolver = appContext.contentResolver
        val raw = runCatching {
            Settings.System.getInt(resolver, Settings.System.SCREEN_BRIGHTNESS)
        }.getOrNull()
        val auto = runCatching {
            Settings.System.getInt(resolver, Settings.System.SCREEN_BRIGHTNESS_MODE) ==
                Settings.System.SCREEN_BRIGHTNESS_MODE_AUTOMATIC
        }.getOrNull()
        return raw to auto
    }

    private fun readScreenTimeoutSeconds(): Int? = runCatching {
        Settings.System.getInt(appContext.contentResolver, Settings.System.SCREEN_OFF_TIMEOUT) / 1_000
    }.getOrNull()
}
