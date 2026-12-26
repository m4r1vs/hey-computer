package io.github.m4r1vs.heycomputer.control

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.AlarmClock
import io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService
import io.github.m4r1vs.heycomputer.accessibility.ScreenTreeResult
import io.github.m4r1vs.heycomputer.accessibility.UiNodeSnapshot
import java.util.Locale
import kotlinx.coroutines.delay
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

class StopwatchController(
    private val appContext: Context,
) {
    companion object {
        private const val SAMSUNG_CLOCK_PACKAGE = "com.sec.android.app.clockpackage"
        private const val LAUNCH_WAIT_MS = 2_500L
        private const val SETTLE_DELAY_MS = 250L
        private const val ACTION_SETTLE_DELAY_MS = 200L

        private val SUPPORTED_COMMANDS = setOf("start", "pause", "resume", "lap", "reset", "status")
        private val TIME_REGEX = Regex("""\b\d{1,2}:\d{2}(?:[.:]\d{1,2})?\b""")
        private val ZERO_TIME_REGEX = Regex("""^0{1,2}:00(?:[.:]0{1,2})?$""")

        private val TAB_LABELS = setOf("stopwatch", "stoppuhr")
        private val START_LABELS = setOf("start", "starten")
        private val PAUSE_LABELS = setOf("stop", "stopp", "pause", "pausieren")
        private val RESUME_LABELS = setOf("resume", "fortsetzen", "weiter")
        private val LAP_LABELS = setOf("lap", "runde")
        private val RESET_LABELS = setOf("reset", "zurücksetzen", "zuruecksetzen")
    }

    private data class StopwatchUiState(
        val elapsed: String?,
        val state: String,
        val startButton: UiNodeSnapshot?,
        val pauseButton: UiNodeSnapshot?,
        val resumeButton: UiNodeSnapshot?,
        val lapButton: UiNodeSnapshot?,
        val resetButton: UiNodeSnapshot?,
    )

    suspend fun execute(command: String): Result<JsonObject> {
        val normalized = command.trim().lowercase(Locale.ROOT)
        if (normalized !in SUPPORTED_COMMANDS) {
            return Result.failure(
                IllegalArgumentException("Unsupported stopwatch command: $command"),
            )
        }

        val service = HarnessAccessibilityService.instance
            ?: return Result.failure(
                IllegalStateException("Accessibility Service must be enabled to control the stopwatch"),
            )

        val (clockPackage, launchIntent) = resolveClockLaunchIntent()
            ?: return Result.failure(
                IllegalStateException("No compatible clock app found for stopwatch control"),
            )

        try {
            service.startActivity(launchIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (e: ActivityNotFoundException) {
            return Result.failure(IllegalStateException("Clock app could not be launched", e))
        } catch (e: SecurityException) {
            return Result.failure(SecurityException("Permission denied launching clock app: ${e.message}", e))
        } catch (e: RuntimeException) {
            return Result.failure(IllegalStateException("Failed to launch clock app: ${e.message}", e))
        }

        var tree = service.waitForUi(
            textContains = null,
            packageName = clockPackage,
            timeoutMs = LAUNCH_WAIT_MS,
        ).tree

        val tabNode = findStopwatchTab(tree)
        if (tabNode != null) {
            service.clickNode(tabNode.index)
            delay(SETTLE_DELAY_MS)
            tree = service.captureScreenTree()
        }

        var uiState = parseStopwatchState(tree)
        var performedAction = "none"
        var alreadyInState = false

        when (normalized) {
            "status" -> Unit

            "start" -> {
                if (uiState.state == "running") {
                    alreadyInState = true
                } else {
                    val target = uiState.startButton ?: uiState.resumeButton
                        ?: return Result.failure(
                            IllegalStateException("Could not find Stopwatch Start button"),
                        )
                    if (!service.clickNode(target.index)) {
                        return Result.failure(IllegalStateException("Failed to tap Stopwatch Start button"))
                    }
                    performedAction = "start"
                }
            }

            "resume" -> {
                if (uiState.state == "running") {
                    alreadyInState = true
                } else {
                    val target = uiState.resumeButton ?: uiState.startButton
                        ?: return Result.failure(
                            IllegalStateException("Could not find Stopwatch Resume button"),
                        )
                    if (!service.clickNode(target.index)) {
                        return Result.failure(IllegalStateException("Failed to tap Stopwatch Resume button"))
                    }
                    performedAction = "resume"
                }
            }

            "pause" -> {
                if (uiState.state == "paused" || uiState.state == "stopped") {
                    alreadyInState = true
                } else {
                    val target = uiState.pauseButton
                        ?: return Result.failure(
                            IllegalStateException("Could not find Stopwatch Pause/Stop button"),
                        )
                    if (!service.clickNode(target.index)) {
                        return Result.failure(IllegalStateException("Failed to tap Stopwatch Pause/Stop button"))
                    }
                    performedAction = "pause"
                }
            }

            "lap" -> {
                val target = uiState.lapButton
                    ?: return Result.failure(
                        IllegalStateException("Stopwatch is not running or Lap button is unavailable"),
                    )
                if (!service.clickNode(target.index)) {
                    return Result.failure(IllegalStateException("Failed to tap Stopwatch Lap button"))
                }
                performedAction = "lap"
            }

            "reset" -> {
                if (uiState.state == "running" && uiState.pauseButton != null) {
                    if (!service.clickNode(uiState.pauseButton.index)) {
                        return Result.failure(IllegalStateException("Failed to pause stopwatch before reset"))
                    }
                    delay(ACTION_SETTLE_DELAY_MS)
                    tree = service.captureScreenTree()
                    uiState = parseStopwatchState(tree)
                }

                val resetTarget = uiState.resetButton
                if (resetTarget != null) {
                    if (!service.clickNode(resetTarget.index)) {
                        return Result.failure(IllegalStateException("Failed to tap Stopwatch Reset button"))
                    }
                    performedAction = "reset"
                } else if (uiState.elapsed != null && ZERO_TIME_REGEX.matches(uiState.elapsed)) {
                    alreadyInState = true
                } else {
                    return Result.failure(
                        IllegalStateException("Could not find Stopwatch Reset button"),
                    )
                }
            }
        }

        if (performedAction != "none") {
            delay(ACTION_SETTLE_DELAY_MS)
            tree = service.captureScreenTree()
            uiState = parseStopwatchState(tree)
        }

        return Result.success(
            buildJsonObject {
                put("command", normalized)
                put("package_name", tree.packageName ?: clockPackage)
                put("state", uiState.state)
                put("elapsed", uiState.elapsed)
                put("performed_action", performedAction)
                put("already_in_state", alreadyInState)
            },
        )
    }

    private fun resolveClockLaunchIntent(): Pair<String, Intent>? {
        val pm = appContext.packageManager
        pm.getLaunchIntentForPackage(SAMSUNG_CLOCK_PACKAGE)?.let {
            return SAMSUNG_CLOCK_PACKAGE to it
        }

        val showAlarms = Intent(AlarmClock.ACTION_SHOW_ALARMS)
        val resolvedPkg = pm.resolveActivity(
            showAlarms,
            PackageManager.ResolveInfoFlags.of(0),
        )?.activityInfo?.packageName ?: return null

        val fallbackLaunch = pm.getLaunchIntentForPackage(resolvedPkg) ?: return null
        return resolvedPkg to fallbackLaunch
    }

    private fun findStopwatchTab(tree: ScreenTreeResult): UiNodeSnapshot? {
        val candidates = tree.nodes.filter { node ->
            val label = nodeLabel(node)
            val idMatches = node.viewId?.contains("stopwatch", ignoreCase = true) == true
            val labelMatches = label != null && (label in TAB_LABELS || label.contains("stopwatch") || label.contains("stoppuhr"))
            val isTimeDisplay = node.text?.let { TIME_REGEX.containsMatchIn(it) } == true
            !isTimeDisplay && (labelMatches || (idMatches && node.clickable))
        }
        return candidates.firstOrNull { node ->
            val label = nodeLabel(node)
            label in TAB_LABELS
        } ?: candidates.firstOrNull { node ->
            node.viewId?.contains("tab", ignoreCase = true) == true
        } ?: candidates.firstOrNull()
    }

    private fun parseStopwatchState(tree: ScreenTreeResult): StopwatchUiState {
        val elapsed = findElapsedTime(tree)
        val startBtn = findButton(tree, START_LABELS)
        val pauseBtn = findButton(tree, PAUSE_LABELS)
        val resumeBtn = findButton(tree, RESUME_LABELS)
        val lapBtn = findButton(tree, LAP_LABELS)
        val resetBtn = findButton(tree, RESET_LABELS)

        val state = when {
            pauseBtn != null -> "running"
            resumeBtn != null -> "paused"
            startBtn != null -> "stopped"
            else -> "unknown"
        }

        return StopwatchUiState(
            elapsed = elapsed,
            state = state,
            startButton = startBtn,
            pauseButton = pauseBtn,
            resumeButton = resumeBtn,
            lapButton = lapBtn,
            resetButton = resetBtn,
        )
    }

    private fun findElapsedTime(tree: ScreenTreeResult): String? {
        for (node in tree.nodes) {
            val viewId = node.viewId?.lowercase(Locale.ROOT)
            val isClockId = viewId != null && (
                viewId.contains("stopwatch_time") ||
                    viewId.contains("stopwatch_minute") ||
                    viewId.contains("stopwatch_second")
                )
            val text = node.text?.trim()
            if (isClockId && !text.isNullOrEmpty()) {
                TIME_REGEX.find(text)?.value?.let { return it }
            }
        }
        for (node in tree.nodes) {
            val text = node.text?.trim() ?: continue
            TIME_REGEX.find(text)?.value?.let { return it }
        }
        return null
    }

    private fun findButton(tree: ScreenTreeResult, labels: Set<String>): UiNodeSnapshot? {
        val candidates = tree.nodes.filter { node ->
            node.enabled && matchesAnyLabel(node, labels)
        }
        return candidates.firstOrNull { it.clickable } ?: candidates.firstOrNull()
    }

    private fun matchesAnyLabel(node: UiNodeSnapshot, labels: Set<String>): Boolean {
        val text = node.text?.trim()?.lowercase(Locale.ROOT)
        val desc = node.contentDesc?.trim()?.lowercase(Locale.ROOT)
        return (text != null && text in labels) || (desc != null && desc in labels)
    }

    private fun nodeLabel(node: UiNodeSnapshot): String? =
        (node.text?.takeIf { it.isNotBlank() } ?: node.contentDesc?.takeIf { it.isNotBlank() })
            ?.trim()
            ?.lowercase(Locale.ROOT)
}
