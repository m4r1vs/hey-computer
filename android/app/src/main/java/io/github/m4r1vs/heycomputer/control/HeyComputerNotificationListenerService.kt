package io.github.m4r1vs.heycomputer.control

import android.app.Notification
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import io.github.m4r1vs.heycomputer.HeyComputerApp
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class HeyComputerNotificationListenerService : NotificationListenerService() {
    companion object {
        @Volatile
        var instance: HeyComputerNotificationListenerService? = null

        private val _isConnected = MutableStateFlow(false)
        val isConnected: StateFlow<Boolean> = _isConnected.asStateFlow()

        var onConnectionChanged: (() -> Unit)? = null
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
        _isConnected.value = true
        // Touching container warms the WebSocket connection when the listener binds.
        (applicationContext as? HeyComputerApp)?.container
        onConnectionChanged?.invoke()
    }

    override fun onListenerDisconnected() {
        disconnect()
        super.onListenerDisconnected()
    }

    override fun onDestroy() {
        disconnect()
        super.onDestroy()
    }

    private fun disconnect() {
        val wasConnected = instance === this || _isConnected.value
        if (instance === this) {
            instance = null
        }
        _isConnected.value = false
        if (wasConnected) {
            onConnectionChanged?.invoke()
        }
    }

    fun listNotifications(
        packageFilter: String? = null,
        limit: Int = 30,
    ): JsonObject {
        val safeLimit = limit.coerceIn(1, 100)
        val normalizedFilter = packageFilter?.trim()?.takeIf { it.isNotEmpty() }
        val active = try {
            activeNotifications ?: emptyArray()
        } catch (_: SecurityException) {
            emptyArray()
        }

        val filtered = active
            .filter { sbn ->
                normalizedFilter == null || sbn.packageName.equals(normalizedFilter, ignoreCase = true)
            }
            .sortedByDescending { it.postTime }

        val displayed = filtered.take(safeLimit)
        val appNameCache = mutableMapOf<String, String?>()

        return buildJsonObject {
            put("total_active", active.size)
            put("count", displayed.size)
            put(
                "notifications",
                buildJsonArray {
                    for (sbn in displayed) {
                        val pkg = sbn.packageName
                        val appName = appNameCache.getOrPut(pkg) { resolveAppLabel(pkg) }
                        val extras = sbn.notification.extras
                        val title = extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()
                        val text = extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString()
                            ?.takeIf { it.isNotEmpty() }
                            ?: extras?.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()
                        val subText = extras?.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString()
                        val actions = sbn.notification.actions.orEmpty()
                        val hasReply = actions.any { it.remoteInputs?.isNotEmpty() == true }

                        add(
                            buildJsonObject {
                                put("key", sbn.key)
                                put("package_name", pkg)
                                put("app_name", appName)
                                put("title", title)
                                put("text", text)
                                put("sub_text", subText)
                                put("post_time_ms", sbn.postTime)
                                put("clearable", sbn.isClearable)
                                put("has_reply", hasReply)
                                put(
                                    "actions",
                                    buildJsonArray {
                                        actions.forEachIndexed { index, action ->
                                            add(
                                                buildJsonObject {
                                                    put("index", index)
                                                    put("title", action.title?.toString())
                                                    put("has_reply", action.remoteInputs?.isNotEmpty() == true)
                                                },
                                            )
                                        }
                                    },
                                )
                            },
                        )
                    }
                },
            )
        }
    }

    fun dismiss(key: String): Result<Unit> = runCatching {
        require(key.isNotBlank()) { "Notification key must not be blank" }
        cancelNotification(key)
    }

    fun dismissAll(): Result<Unit> = runCatching {
        cancelAllNotifications()
    }

    fun reply(key: String, text: String): Result<Unit> = runCatching {
        val sbn = findActiveNotification(key)
            ?: throw NoSuchElementException("Notification not found: $key")
        val action = sbn.notification.actions.orEmpty()
            .firstOrNull { it.remoteInputs?.isNotEmpty() == true }
            ?: throw IllegalStateException("Notification has no reply action")
        val remoteInputs = action.remoteInputs
            ?: throw IllegalStateException("Notification has no remote inputs")
        val pendingIntent = action.actionIntent
            ?: throw IllegalStateException("Reply action has no PendingIntent")

        val results = Bundle().apply {
            for (input in remoteInputs) {
                putCharSequence(input.resultKey, text)
            }
        }
        val fillInIntent = Intent()
        RemoteInput.addResultsToIntent(remoteInputs, fillInIntent, results)
        pendingIntent.send(this, 0, fillInIntent)
    }

    fun invokeAction(key: String, actionIndex: Int): Result<Unit> = runCatching {
        val sbn = findActiveNotification(key)
            ?: throw NoSuchElementException("Notification not found: $key")
        val action = sbn.notification.actions.orEmpty().getOrNull(actionIndex)
            ?: throw IndexOutOfBoundsException("Action index $actionIndex out of range")
        val pendingIntent = action.actionIntent
            ?: throw IllegalStateException("Notification action has no PendingIntent")
        pendingIntent.send()
    }

    fun activeMediaControllers(): List<MediaController> {
        val manager = getSystemService(MediaSessionManager::class.java) ?: return emptyList()
        val component = ComponentName(this, HeyComputerNotificationListenerService::class.java)
        return runCatching { manager.getActiveSessions(component) }.getOrDefault(emptyList())
    }

    private fun findActiveNotification(key: String): StatusBarNotification? =
        activeNotifications?.firstOrNull { it.key == key }

    private fun resolveAppLabel(packageName: String): String? = runCatching {
        val info = packageManager.getApplicationInfo(
            packageName,
            PackageManager.ApplicationInfoFlags.of(0),
        )
        packageManager.getApplicationLabel(info).toString()
    }.getOrNull()
}
