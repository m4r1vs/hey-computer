package io.github.m4r1vs.heycomputer.control

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.provider.AlarmClock
import io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService
import java.util.Locale
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class ClockController(
    private val appContext: Context,
    private val activeOverlayContextProvider: () -> Context? = { null },
) {
    fun resolveLaunchContext(): Context =
        activeOverlayContextProvider() ?: HarnessAccessibilityService.instance ?: appContext

    fun setAlarm(
        hour: Int,
        minute: Int,
        message: String? = null,
        days: List<Int>? = null,
        vibrate: Boolean = true,
        skipUi: Boolean = true,
    ): Result<JsonObject> {
        if (hour !in 0..23) {
            return Result.failure(IllegalArgumentException("Alarm hour must be between 0 and 23"))
        }
        if (minute !in 0..59) {
            return Result.failure(IllegalArgumentException("Alarm minute must be between 0 and 59"))
        }
        if (days != null && days.any { it !in 1..7 }) {
            return Result.failure(IllegalArgumentException("Alarm days must use Calendar weekday values 1..7"))
        }

        val intent = Intent(AlarmClock.ACTION_SET_ALARM).apply {
            putExtra(AlarmClock.EXTRA_HOUR, hour)
            putExtra(AlarmClock.EXTRA_MINUTES, minute)
            putExtra(AlarmClock.EXTRA_VIBRATE, vibrate)
            putExtra(AlarmClock.EXTRA_SKIP_UI, skipUi)
            if (!message.isNullOrBlank()) {
                putExtra(AlarmClock.EXTRA_MESSAGE, message)
            }
            if (!days.isNullOrEmpty()) {
                putIntegerArrayListExtra(AlarmClock.EXTRA_DAYS, ArrayList(days))
            }
        }

        return launchClockIntent(
            intent = intent,
            actionLabel = "set_alarm",
            payload = buildJsonObject {
                put("action", "set_alarm")
                put("hour", hour)
                put("minute", minute)
                put("message", message)
                put("vibrate", vibrate)
                put("skip_ui", skipUi)
                if (days != null) {
                    put("days", buildJsonArray { days.forEach { add(kotlinx.serialization.json.JsonPrimitive(it)) } })
                }
            },
        )
    }

    fun dismissAlarm(
        searchMode: String? = null,
        message: String? = null,
        hour: Int? = null,
        minute: Int? = null,
    ): Result<JsonObject> {
        if (hour != null && hour !in 0..23) {
            return Result.failure(IllegalArgumentException("Alarm hour must be between 0 and 23"))
        }
        if (minute != null && minute !in 0..59) {
            return Result.failure(IllegalArgumentException("Alarm minute must be between 0 and 59"))
        }

        val resolvedMode = when (searchMode?.trim()?.lowercase(Locale.ROOT)) {
            null, "" -> null
            "time", AlarmClock.ALARM_SEARCH_MODE_TIME.lowercase(Locale.ROOT) -> AlarmClock.ALARM_SEARCH_MODE_TIME
            "next", AlarmClock.ALARM_SEARCH_MODE_NEXT.lowercase(Locale.ROOT) -> AlarmClock.ALARM_SEARCH_MODE_NEXT
            "all", AlarmClock.ALARM_SEARCH_MODE_ALL.lowercase(Locale.ROOT) -> AlarmClock.ALARM_SEARCH_MODE_ALL
            "label", AlarmClock.ALARM_SEARCH_MODE_LABEL.lowercase(Locale.ROOT) -> AlarmClock.ALARM_SEARCH_MODE_LABEL
            else -> return Result.failure(IllegalArgumentException("Unsupported alarm search mode: $searchMode"))
        }

        val intent = Intent(AlarmClock.ACTION_DISMISS_ALARM).apply {
            putExtra(AlarmClock.EXTRA_SKIP_UI, true)
            if (resolvedMode != null) {
                putExtra(AlarmClock.EXTRA_ALARM_SEARCH_MODE, resolvedMode)
            }
            if (!message.isNullOrBlank()) {
                putExtra(AlarmClock.EXTRA_MESSAGE, message)
            }
            if (hour != null) {
                putExtra(AlarmClock.EXTRA_HOUR, hour)
            }
            if (minute != null) {
                putExtra(AlarmClock.EXTRA_MINUTES, minute)
            }
        }

        return launchClockIntent(
            intent = intent,
            actionLabel = "dismiss_alarm",
            payload = buildJsonObject {
                put("action", "dismiss_alarm")
                put("search_mode", resolvedMode)
                put("message", message)
                put("hour", hour)
                put("minute", minute)
            },
        )
    }

    fun snoozeAlarm(): Result<JsonObject> {
        val intent = Intent(AlarmClock.ACTION_SNOOZE_ALARM).apply {
            putExtra(AlarmClock.EXTRA_SKIP_UI, true)
        }
        return launchClockIntent(
            intent = intent,
            actionLabel = "snooze_alarm",
            payload = buildJsonObject {
                put("action", "snooze_alarm")
            },
        )
    }

    fun showAlarms(): Result<JsonObject> {
        return launchClockIntent(
            intent = Intent(AlarmClock.ACTION_SHOW_ALARMS),
            actionLabel = "show_alarms",
            payload = buildJsonObject {
                put("action", "show_alarms")
            },
        )
    }

    fun setTimer(
        lengthSeconds: Int,
        message: String? = null,
        skipUi: Boolean = true,
    ): Result<JsonObject> {
        if (lengthSeconds !in 1..86_400) {
            return Result.failure(IllegalArgumentException("Timer length must be between 1 and 86400 seconds"))
        }

        val intent = Intent(AlarmClock.ACTION_SET_TIMER).apply {
            putExtra(AlarmClock.EXTRA_LENGTH, lengthSeconds)
            putExtra(AlarmClock.EXTRA_SKIP_UI, skipUi)
            if (!message.isNullOrBlank()) {
                putExtra(AlarmClock.EXTRA_MESSAGE, message)
            }
        }

        return launchClockIntent(
            intent = intent,
            actionLabel = "set_timer",
            payload = buildJsonObject {
                put("action", "set_timer")
                put("length_seconds", lengthSeconds)
                put("message", message)
                put("skip_ui", skipUi)
            },
        )
    }

    fun dismissTimer(): Result<JsonObject> {
        val intent = Intent(AlarmClock.ACTION_DISMISS_TIMER).apply {
            putExtra(AlarmClock.EXTRA_SKIP_UI, true)
        }
        return launchClockIntent(
            intent = intent,
            actionLabel = "dismiss_timer",
            payload = buildJsonObject {
                put("action", "dismiss_timer")
            },
        )
    }

    fun showTimers(): Result<JsonObject> {
        return launchClockIntent(
            intent = Intent(AlarmClock.ACTION_SHOW_TIMERS),
            actionLabel = "show_timers",
            payload = buildJsonObject {
                put("action", "show_timers")
            },
        )
    }

    private fun launchClockIntent(
        intent: Intent,
        actionLabel: String,
        payload: JsonObject,
    ): Result<JsonObject> {
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            resolveLaunchContext().startActivity(intent)
            Result.success(payload)
        } catch (e: ActivityNotFoundException) {
            Result.failure(IllegalStateException("No clock app can handle $actionLabel", e))
        } catch (e: SecurityException) {
            Result.failure(SecurityException("Permission denied while launching $actionLabel: ${e.message}", e))
        } catch (e: RuntimeException) {
            Result.failure(IllegalStateException("Failed to launch $actionLabel: ${e.message}", e))
        }
    }
}
