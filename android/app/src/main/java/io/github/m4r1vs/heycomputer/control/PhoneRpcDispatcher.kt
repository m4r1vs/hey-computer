package io.github.m4r1vs.heycomputer.control

import io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService
import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.net.HeyComputerWsClient
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wire.Actor
import io.github.m4r1vs.heycomputer.wire.AudioStream
import io.github.m4r1vs.heycomputer.wire.DndMode
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.MediaCommand
import io.github.m4r1vs.heycomputer.wire.NodeCapabilities
import io.github.m4r1vs.heycomputer.wire.NodeErrorCode
import io.github.m4r1vs.heycomputer.wire.NodeExecAuth
import io.github.m4r1vs.heycomputer.wire.NodePresence
import io.github.m4r1vs.heycomputer.wire.NodeRpc
import io.github.m4r1vs.heycomputer.wire.NodeRpcResult
import io.github.m4r1vs.heycomputer.wire.PhoneClockAction
import io.github.m4r1vs.heycomputer.wire.PhoneDeviceAction
import io.github.m4r1vs.heycomputer.wire.PhoneGlobalAction
import io.github.m4r1vs.heycomputer.wire.PhoneNotificationAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiStep
import io.github.m4r1vs.heycomputer.wire.RingerMode
import io.github.m4r1vs.heycomputer.wire.ScrollDirection
import io.github.m4r1vs.heycomputer.wire.StopwatchCommand
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

interface PhoneActionHandler {
    suspend fun handleClock(action: PhoneClockAction): NodeRpcResult
    suspend fun handleDevice(action: PhoneDeviceAction): NodeRpcResult
    suspend fun handleNotification(action: PhoneNotificationAction): NodeRpcResult
    suspend fun handleUi(action: PhoneUiAction): NodeRpcResult
    suspend fun handleUiBatch(
        action: PhoneUiAction.Batch,
        isStopped: () -> Boolean,
        runStep: suspend (PhoneUiStep, suspend () -> Unit) -> Unit,
    ): NodeRpcResult = handleUi(action)
    suspend fun handleUiScrollCollect(
        action: PhoneUiAction.ScrollCollect,
        isStopped: () -> Boolean,
        onSwipe: (start: ScreenPoint, end: ScreenPoint, durationMs: Int) -> Unit = { _, _, _ -> },
    ): NodeRpcResult = handleUi(action)
    suspend fun handleUiGesturePath(
        action: PhoneUiAction.GesturePath,
        isStopped: () -> Boolean,
        onStroke: (
            primary: List<ScreenPoint>,
            secondary: List<ScreenPoint>?,
            holdStartMs: Int,
            durationMs: Int,
            holdEndMs: Int,
            isFirst: Boolean,
        ) -> Unit = { _, _, _, _, _, _ -> },
    ): NodeRpcResult = handleUi(action)
    suspend fun handleClipboardCopy(text: String): NodeRpcResult
    suspend fun handleOpenUrl(url: String): NodeRpcResult
}

class AndroidPhoneActionHandler(
    private val clockController: ClockController,
    private val stopwatchController: StopwatchController,
    private val deviceControlExecutor: DeviceControlExecutor,
) : PhoneActionHandler {

    override suspend fun handleClock(action: PhoneClockAction): NodeRpcResult = when (action) {
        is PhoneClockAction.SetAlarm -> withContext(Dispatchers.Main.immediate) {
            clockController.setAlarm(
                hour = action.hour,
                minute = action.minute,
                message = action.message,
                days = action.days?.map { it.toCalendarDay() },
                vibrate = action.vibrate ?: true,
                skipUi = action.skipUi ?: true,
            ).toPhoneJsonResult()
        }

        is PhoneClockAction.DismissAlarm -> withContext(Dispatchers.Main.immediate) {
            clockController.dismissAlarm(
                searchMode = action.searchMode,
                message = action.message,
                hour = action.hour,
                minute = action.minute,
            ).toPhoneJsonResult()
        }

        PhoneClockAction.SnoozeAlarm -> withContext(Dispatchers.Main.immediate) {
            clockController.snoozeAlarm().toPhoneJsonResult()
        }

        PhoneClockAction.ShowAlarms -> withContext(Dispatchers.Main.immediate) {
            clockController.showAlarms().toPhoneJsonResult()
        }

        is PhoneClockAction.SetTimer -> withContext(Dispatchers.Main.immediate) {
            clockController.setTimer(
                lengthSeconds = action.lengthSeconds,
                message = action.message,
                skipUi = action.skipUi ?: true,
            ).toPhoneJsonResult()
        }

        PhoneClockAction.DismissTimer -> withContext(Dispatchers.Main.immediate) {
            clockController.dismissTimer().toPhoneJsonResult()
        }

        PhoneClockAction.ShowTimers -> withContext(Dispatchers.Main.immediate) {
            clockController.showTimers().toPhoneJsonResult()
        }

        is PhoneClockAction.Stopwatch -> {
            if (!HarnessAccessibilityService.isConnected.value || HarnessAccessibilityService.instance == null) {
                NodeRpcResult.Error(
                    code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                    message = "Accessibility Service must be enabled for stopwatch control",
                )
            } else {
                stopwatchController.execute(action.command.toWireName()).toPhoneJsonResult()
            }
        }
    }

    override suspend fun handleDevice(action: PhoneDeviceAction): NodeRpcResult = when (action) {
        PhoneDeviceAction.GetState -> withContext(Dispatchers.IO) {
            NodeRpcResult.PhoneJson(deviceControlExecutor.getState())
        }

        is PhoneDeviceAction.SetVolume -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.setVolume(
                stream = action.stream.toWireName(),
                levelPercent = action.levelPercent,
                deltaSteps = action.deltaSteps,
                mute = action.mute,
            ).toPhoneJsonResult()
        }

        is PhoneDeviceAction.SetRingerMode -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.setRingerMode(action.mode.toWireName()).toPhoneJsonResult()
        }

        is PhoneDeviceAction.MediaControl -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.mediaControl(action.command.toWireName()).toPhoneJsonResult()
        }

        is PhoneDeviceAction.SetDnd -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.setDnd(action.mode.toWireName()).toPhoneJsonResult()
        }

        is PhoneDeviceAction.SetFlashlight -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.setFlashlight(action.enabled).toPhoneJsonResult()
        }

        is PhoneDeviceAction.SetBrightness -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.setBrightness(
                levelPercent = action.levelPercent,
                auto = action.auto,
            ).toPhoneJsonResult()
        }

        is PhoneDeviceAction.SetScreenTimeout -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.setScreenTimeout(action.seconds).toPhoneJsonResult()
        }

        is PhoneDeviceAction.ListApps -> withContext(Dispatchers.IO) {
            NodeRpcResult.PhoneJson(
                deviceControlExecutor.listApps(
                    query = action.query,
                    limit = action.limit ?: 50,
                ),
            )
        }

        is PhoneDeviceAction.LaunchApp -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.launchApp(
                packageName = action.packageName,
                appName = action.appName,
            ).toPhoneJsonResult()
        }

        is PhoneDeviceAction.OpenIntent -> withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.openIntent(
                action = action.action,
                uri = action.uri,
                packageName = action.packageName,
                mimeType = action.mimeType,
                extras = action.extras,
            ).toPhoneJsonResult()
        }
    }

    override suspend fun handleNotification(action: PhoneNotificationAction): NodeRpcResult {
        val service = HeyComputerNotificationListenerService.instance
            ?: return NodeRpcResult.Error(
                code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                message = "Notification Listener access must be enabled for notification control",
            )
        return when (action) {
            is PhoneNotificationAction.ListNotifications -> withContext(Dispatchers.IO) {
                NodeRpcResult.PhoneJson(
                    service.listNotifications(
                        packageFilter = action.packageName,
                        limit = action.limit ?: 30,
                    ),
                )
            }

            is PhoneNotificationAction.Dismiss -> withContext(Dispatchers.Main.immediate) {
                service.dismiss(action.key).toOkResult()
            }

            PhoneNotificationAction.DismissAll -> withContext(Dispatchers.Main.immediate) {
                service.dismissAll().toOkResult()
            }

            is PhoneNotificationAction.Reply -> withContext(Dispatchers.Main.immediate) {
                service.reply(action.key, action.text).toOkResult()
            }

            is PhoneNotificationAction.InvokeAction -> withContext(Dispatchers.Main.immediate) {
                service.invokeAction(action.key, action.actionIndex).toOkResult()
            }
        }
    }

    override suspend fun handleUi(action: PhoneUiAction): NodeRpcResult {
        val service = HarnessAccessibilityService.instance
            ?: return NodeRpcResult.Error(
                code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                message = "Accessibility Service must be enabled for UI control",
            )
        return when (action) {
            is PhoneUiAction.CaptureTree -> withContext(Dispatchers.Main.immediate) {
                val tree = service.captureScreenTree(
                    maxNodes = action.maxNodes ?: 120,
                    includeNonInteractive = action.includeNonInteractive ?: false,
                )
                NodeRpcResult.PhoneJson(service.toJson(tree))
            }

            is PhoneUiAction.ClickNode -> {
                val res = service.clickNodeDetailed(
                    index = action.index,
                    longClick = action.longClick ?: false,
                )
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.TapNode -> {
                val res = service.tapNodeDetailed(
                    index = action.index,
                    longClick = action.longClick ?: false,
                    count = action.count ?: 1,
                )
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.SetText -> {
                val res = service.setTextOnNodeDetailed(
                    index = action.index,
                    text = action.text,
                    submit = action.submit ?: false,
                )
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.ScrollNode -> {
                val ok = service.scrollNode(
                    index = action.index,
                    direction = action.direction.toWireName(),
                )
                val res = if (ok) {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(ok = true)
                } else {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(
                        ok = false,
                        error = "Failed to scroll ${action.direction.toWireName()}",
                    )
                }
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.Tap -> {
                val ok = service.tapCoordinates(
                    x = action.x.toFloat(),
                    y = action.y.toFloat(),
                    durationMs = action.durationMs?.toLong() ?: 50L,
                    count = action.count ?: 1,
                )
                val res = if (ok) {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(ok = true)
                } else {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(
                        ok = false,
                        error = "Failed to tap (${action.x}, ${action.y})",
                    )
                }
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.Swipe -> {
                val ok = service.swipe(
                    startX = action.startX.toFloat(),
                    startY = action.startY.toFloat(),
                    endX = action.endX.toFloat(),
                    endY = action.endY.toFloat(),
                    durationMs = action.durationMs?.toLong() ?: 300L,
                )
                val res = if (ok) {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(ok = true)
                } else {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(
                        ok = false,
                        error = "Failed to swipe from (${action.startX}, ${action.startY}) to (${action.endX}, ${action.endY})",
                    )
                }
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.GesturePath -> handleUiGesturePath(action, isStopped = { false })

            is PhoneUiAction.Pinch -> {
                val ok = service.pinch(
                    cx = action.x.toFloat(),
                    cy = action.y.toFloat(),
                    startDistance = action.startDistance.toFloat(),
                    endDistance = action.endDistance.toFloat(),
                    angleDeg = action.angleDeg?.toFloat() ?: 45f,
                    rotationDeg = action.rotationDeg?.toFloat() ?: 0f,
                    durationMs = action.durationMs?.toLong() ?: 350L,
                )
                val res = if (ok) {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(ok = true)
                } else {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(
                        ok = false,
                        error = "Failed to pinch at (${action.x}, ${action.y})",
                    )
                }
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.GlobalAction -> {
                val ok = withContext(Dispatchers.Main.immediate) {
                    service.performGlobalActionByName(action.action.toWireName())
                }
                val res = if (ok) {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(ok = true)
                } else {
                    io.github.m4r1vs.heycomputer.accessibility.UiOpResult(
                        ok = false,
                        error = "Global action '${action.action.toWireName()}' failed",
                    )
                }
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.HideKeyboard -> {
                val res = service.hideKeyboardDetailed()
                opResultToRpc(service, res, action.returnTree, action.settleMs)
            }

            is PhoneUiAction.WaitMs -> {
                val safeMs = action.ms.coerceIn(1, 5_000).toLong()
                delay(safeMs)
                NodeRpcResult.Ok
            }

            is PhoneUiAction.Screenshot -> {
                val capture = service.takeScreenshotBase64(
                    maxWidth = action.maxWidth ?: 1080,
                    quality = action.quality ?: 75,
                )
                capture.fold(
                    onSuccess = { shot ->
                        NodeRpcResult.PhoneScreenshot(
                            mimeType = shot.mimeType,
                            dataBase64 = shot.dataBase64,
                            width = shot.width,
                            height = shot.height,
                            screenWidth = shot.screenWidth.takeIf { it > 0 },
                            screenHeight = shot.screenHeight.takeIf { it > 0 },
                            packageName = shot.packageName,
                        )
                    },
                    onFailure = { error -> error.toRpcError() },
                )
            }

            is PhoneUiAction.WaitForUi -> {
                val res = service.waitForUi(
                    textContains = action.textContains,
                    textAny = action.textAny,
                    textAbsent = action.textAbsent,
                    packageName = action.packageName,
                    imeVisible = action.imeVisible,
                    timeoutMs = action.timeoutMs?.toLong() ?: 3_000L,
                )
                val treeJson = service.toJson(res.tree)
                NodeRpcResult.PhoneJson(
                    buildJsonObject {
                        for ((k, v) in treeJson) put(k, v)
                        put("matched", res.matched)
                    },
                )
            }

            is PhoneUiAction.Batch -> handleUiBatch(action, isStopped = { false }) { _, block -> block() }

            is PhoneUiAction.ScrollCollect -> handleUiScrollCollect(action, isStopped = { false })
        }
    }

    override suspend fun handleUiGesturePath(
        action: PhoneUiAction.GesturePath,
        isStopped: () -> Boolean,
        onStroke: (
            primary: List<ScreenPoint>,
            secondary: List<ScreenPoint>?,
            holdStartMs: Int,
            durationMs: Int,
            holdEndMs: Int,
            isFirst: Boolean,
        ) -> Unit,
    ): NodeRpcResult {
        val service = HarnessAccessibilityService.instance
            ?: return NodeRpcResult.Error(
                code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                message = "Accessibility Service must be enabled for UI control",
            )
        val res = service.dispatchGesturePath(
            strokes = action.strokes,
            pauseMs = action.pauseMs?.toLong() ?: 60L,
            simultaneous = action.simultaneous ?: false,
            isStopped = isStopped,
            onStroke = onStroke,
        )
        if (res.error == "stopped" || isStopped()) {
            return NodeRpcResult.Error(
                code = NodeErrorCode.FAILED,
                message = "The owner took the phone back and stopped this turn. Do not try again.",
            )
        }
        return opResultToRpc(service, res, action.returnTree, action.settleMs)
    }

    override suspend fun handleUiScrollCollect(
        action: PhoneUiAction.ScrollCollect,
        isStopped: () -> Boolean,
        onSwipe: (start: ScreenPoint, end: ScreenPoint, durationMs: Int) -> Unit,
    ): NodeRpcResult {
        val service = HarnessAccessibilityService.instance
            ?: return NodeRpcResult.Error(
                code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                message = "Accessibility Service must be enabled for UI control",
            )
        val res = service.scrollCollect(
            index = action.index,
            direction = action.direction?.toWireName() ?: "down",
            maxSwipes = action.maxSwipes ?: 25,
            swipePercent = action.swipePercent ?: 65,
            settleMs = action.settleMs?.toLong() ?: 200L,
            stopOnUnchanged = action.stopOnUnchanged ?: 2,
            stopWhenText = action.stopWhenText,
            viewIds = action.viewIds,
            returnTree = action.returnTree ?: false,
            isStopped = isStopped,
            onSwipe = onSwipe,
        )
        if (res.stoppedReason == "stopped" || isStopped()) {
            return NodeRpcResult.Error(
                code = NodeErrorCode.FAILED,
                message = "The owner took the phone back and stopped this turn. Do not try again.",
            )
        }
        return NodeRpcResult.PhoneJson(
            buildJsonObject {
                put("scroll_collect", true)
                res.packageName?.let { put("package_name", it) }
                put("item_count", res.items.size)
                put("swipes", res.swipes)
                put("gap_swipes", res.gapSwipes)
                put("reached_end", res.reachedEnd)
                put("stopped_reason", res.stoppedReason)
                put(
                    "items",
                    buildJsonArray {
                        for (row in res.items) {
                            add(buildJsonArray { row.forEach { add(JsonPrimitive(it)) } })
                        }
                    },
                )
                res.finalTree?.let { put("tree", service.toJson(it)) }
            },
        )
    }

    override suspend fun handleUiBatch(
        action: PhoneUiAction.Batch,
        isStopped: () -> Boolean,
        runStep: suspend (PhoneUiStep, suspend () -> Unit) -> Unit,
    ): NodeRpcResult {
        val service = HarnessAccessibilityService.instance
            ?: return NodeRpcResult.Error(
                code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                message = "Accessibility Service must be enabled for UI control",
            )
        if (action.steps.isEmpty() || action.steps.size > MAX_BATCH_STEPS) {
            return NodeRpcResult.Error(
                code = NodeErrorCode.INVALID_ARGUMENT,
                message = "Batch must contain between 1 and $MAX_BATCH_STEPS steps",
            )
        }
        val stopOnError = action.stopOnError ?: true
        val stepSummaries = mutableListOf<JsonObject>()
        var lastTree: io.github.m4r1vs.heycomputer.accessibility.ScreenTreeResult? = null
        var allOk = true
        var completed = 0

        for ((idx, step) in action.steps.withIndex()) {
            if (isStopped()) {
                return NodeRpcResult.Error(
                    code = NodeErrorCode.FAILED,
                    message = "The owner took the phone back and stopped this turn. Do not try again.",
                )
            }
            var stepOk = true
            var stepErr: String? = null
            var submitted: Boolean? = null
            var dismissed: Boolean? = null
            var matched: Boolean? = null
            var stepOp = ""
            var capturedHere: io.github.m4r1vs.heycomputer.accessibility.ScreenTreeResult? = null

            runStep(step) {
                when (step) {
                    is PhoneUiStep.CaptureTree -> {
                        stepOp = "capture_tree"
                        capturedHere = withContext(Dispatchers.Main.immediate) {
                            service.captureScreenTree(
                                maxNodes = step.maxNodes ?: 120,
                                includeNonInteractive = step.includeNonInteractive ?: false,
                            )
                        }
                    }

                    is PhoneUiStep.ClickNode -> {
                        stepOp = "click_node"
                        val r = service.clickNodeDetailed(step.index, step.longClick ?: false)
                        stepOk = r.ok
                        stepErr = r.error
                    }

                    is PhoneUiStep.TapNode -> {
                        stepOp = "tap_node"
                        val r = service.tapNodeDetailed(step.index, step.longClick ?: false, step.count ?: 1)
                        stepOk = r.ok
                        stepErr = r.error
                    }

                    is PhoneUiStep.SetText -> {
                        stepOp = "set_text"
                        val r = service.setTextOnNodeDetailed(step.index, step.text, step.submit ?: false)
                        stepOk = r.ok
                        stepErr = r.error
                        submitted = r.submitted
                    }

                    is PhoneUiStep.ScrollNode -> {
                        stepOp = "scroll_node"
                        stepOk = service.scrollNode(step.index, step.direction.toWireName())
                        if (!stepOk) stepErr = "Failed to scroll ${step.direction.toWireName()}"
                    }

                    is PhoneUiStep.Tap -> {
                        stepOp = "tap"
                        stepOk = service.tapCoordinates(
                            step.x.toFloat(),
                            step.y.toFloat(),
                            step.durationMs?.toLong() ?: 50L,
                            step.count ?: 1,
                        )
                        if (!stepOk) stepErr = "Failed to tap (${step.x}, ${step.y})"
                    }

                    is PhoneUiStep.Swipe -> {
                        stepOp = "swipe"
                        stepOk = service.swipe(
                            step.startX.toFloat(),
                            step.startY.toFloat(),
                            step.endX.toFloat(),
                            step.endY.toFloat(),
                            step.durationMs?.toLong() ?: 300L,
                        )
                        if (!stepOk) stepErr = "Failed to swipe"
                    }

                    is PhoneUiStep.GesturePath -> {
                        stepOp = "gesture_path"
                        val r = service.dispatchGesturePath(
                            strokes = step.strokes,
                            pauseMs = step.pauseMs?.toLong() ?: 60L,
                            simultaneous = step.simultaneous ?: false,
                            isStopped = isStopped,
                        )
                        stepOk = r.ok
                        stepErr = r.error
                    }

                    is PhoneUiStep.Pinch -> {
                        stepOp = "pinch"
                        stepOk = service.pinch(
                            cx = step.x.toFloat(),
                            cy = step.y.toFloat(),
                            startDistance = step.startDistance.toFloat(),
                            endDistance = step.endDistance.toFloat(),
                            angleDeg = step.angleDeg?.toFloat() ?: 45f,
                            rotationDeg = step.rotationDeg?.toFloat() ?: 0f,
                            durationMs = step.durationMs?.toLong() ?: 350L,
                        )
                        if (!stepOk) stepErr = "Failed to pinch at (${step.x}, ${step.y})"
                    }

                    is PhoneUiStep.GlobalAction -> {
                        stepOp = "global_action"
                        stepOk = withContext(Dispatchers.Main.immediate) {
                            service.performGlobalActionByName(step.action.toWireName())
                        }
                        if (!stepOk) stepErr = "Global action '${step.action.toWireName()}' failed"
                    }

                    PhoneUiStep.HideKeyboard -> {
                        stepOp = "hide_keyboard"
                        val r = service.hideKeyboardDetailed()
                        stepOk = r.ok
                        stepErr = r.error
                        dismissed = r.dismissed
                    }

                    is PhoneUiStep.WaitMs -> {
                        stepOp = "wait_ms"
                        delay(step.ms.coerceIn(1, 5_000).toLong())
                    }

                    is PhoneUiStep.WaitForUi -> {
                        stepOp = "wait_for_ui"
                        val res = service.waitForUi(
                            textContains = step.textContains,
                            textAny = step.textAny,
                            textAbsent = step.textAbsent,
                            packageName = step.packageName,
                            imeVisible = step.imeVisible,
                            timeoutMs = step.timeoutMs?.toLong() ?: 3_000L,
                        )
                        capturedHere = res.tree
                        matched = res.matched
                        if (!res.matched) {
                            stepOk = false
                            stepErr = "timed out waiting for UI"
                        }
                    }
                }
            }

            if (isStopped()) {
                return NodeRpcResult.Error(
                    code = NodeErrorCode.FAILED,
                    message = "The owner took the phone back and stopped this turn. Do not try again.",
                )
            }

            if (capturedHere != null) {
                lastTree = capturedHere
            } else if (stepOk) {
                // Any mutating step invalidates an earlier captured tree in this batch.
                if (step !is PhoneUiStep.WaitMs) lastTree = null
            }

            stepSummaries += buildJsonObject {
                put("step", idx)
                put("op", stepOp)
                put("ok", stepOk)
                submitted?.let { put("submitted", it) }
                dismissed?.let { put("dismissed", it) }
                matched?.let { put("matched", it) }
                stepErr?.let { put("error", it) }
            }
            if (stepOk) {
                completed++
            } else {
                allOk = false
                if (stopOnError) break
            }
        }

        val wantTree = action.returnTree == true || (!allOk && lastTree == null)
        val finalTree = when {
            lastTree != null -> lastTree
            wantTree -> service.settleAndCapture(action.settleMs)
            else -> null
        }

        return NodeRpcResult.PhoneJson(
            buildJsonObject {
                put("ok", allOk)
                put("completed", completed)
                put("total", action.steps.size)
                put("steps", buildJsonArray { stepSummaries.forEach(::add) })
                if (finalTree != null) {
                    put("tree", service.toJson(finalTree))
                }
            },
        )
    }

    private suspend fun opResultToRpc(
        service: HarnessAccessibilityService,
        res: io.github.m4r1vs.heycomputer.accessibility.UiOpResult,
        returnTree: Boolean?,
        settleMs: Int?,
    ): NodeRpcResult {
        if (!res.ok) {
            return NodeRpcResult.Error(
                code = NodeErrorCode.FAILED,
                message = res.error ?: "UI action failed",
            )
        }
        val includeTree = returnTree == true
        val hasExtra = res.submitted != null || res.wasVisible != null || res.dismissed != null
        if (!includeTree && !hasExtra) {
            return NodeRpcResult.Ok
        }
        val tree = if (includeTree) service.settleAndCapture(settleMs) else null
        return NodeRpcResult.PhoneJson(
            buildJsonObject {
                put("ok", true)
                res.submitted?.let { put("submitted", it) }
                res.wasVisible?.let { put("was_visible", it) }
                res.dismissed?.let { put("dismissed", it) }
                if (tree != null) {
                    put("tree", service.toJson(tree))
                }
            },
        )
    }

    private companion object {
        const val MAX_BATCH_STEPS = 20
    }

    override suspend fun handleClipboardCopy(text: String): NodeRpcResult =
        withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.copyToClipboard(text).toPhoneJsonResult()
        }

    override suspend fun handleOpenUrl(url: String): NodeRpcResult =
        withContext(Dispatchers.Main.immediate) {
            deviceControlExecutor.openUrl(url).toPhoneJsonResult()
        }

    private fun Result<JsonObject>.toPhoneJsonResult(): NodeRpcResult = fold(
        onSuccess = { NodeRpcResult.PhoneJson(it) },
        onFailure = { it.toRpcError() },
    )

    private fun Result<Unit>.toOkResult(): NodeRpcResult = fold(
        onSuccess = { NodeRpcResult.Ok },
        onFailure = { it.toRpcError() },
    )

    private fun Throwable.toRpcError(): NodeRpcResult.Error {
        val code = when (this) {
            is IllegalArgumentException -> NodeErrorCode.INVALID_ARGUMENT
            else -> NodeErrorCode.FAILED
        }
        return NodeRpcResult.Error(
            code = code,
            message = message?.takeIf { it.isNotBlank() } ?: javaClass.simpleName,
        )
    }

    private fun StopwatchCommand.toWireName(): String = when (this) {
        StopwatchCommand.START -> "start"
        StopwatchCommand.PAUSE -> "pause"
        StopwatchCommand.RESUME -> "resume"
        StopwatchCommand.LAP -> "lap"
        StopwatchCommand.RESET -> "reset"
        StopwatchCommand.STATUS -> "status"
    }

    private fun AudioStream.toWireName(): String = when (this) {
        AudioStream.MEDIA -> "media"
        AudioStream.RING -> "ring"
        AudioStream.ALARM -> "alarm"
        AudioStream.NOTIFICATION -> "notification"
        AudioStream.CALL -> "call"
    }

    private fun RingerMode.toWireName(): String = when (this) {
        RingerMode.NORMAL -> "normal"
        RingerMode.VIBRATE -> "vibrate"
        RingerMode.SILENT -> "silent"
    }

    private fun MediaCommand.toWireName(): String = when (this) {
        MediaCommand.PLAY -> "play"
        MediaCommand.PAUSE -> "pause"
        MediaCommand.TOGGLE -> "toggle"
        MediaCommand.NEXT -> "next"
        MediaCommand.PREVIOUS -> "previous"
        MediaCommand.STOP -> "stop"
    }

    private fun DndMode.toWireName(): String = when (this) {
        DndMode.OFF -> "off"
        DndMode.PRIORITY -> "priority"
        DndMode.ALARMS_ONLY -> "alarms_only"
        DndMode.TOTAL_SILENCE -> "total_silence"
    }

    private fun ScrollDirection.toWireName(): String = when (this) {
        ScrollDirection.UP -> "up"
        ScrollDirection.DOWN -> "down"
        ScrollDirection.LEFT -> "left"
        ScrollDirection.RIGHT -> "right"
    }

    private fun PhoneGlobalAction.toWireName(): String = when (this) {
        PhoneGlobalAction.BACK -> "back"
        PhoneGlobalAction.HOME -> "home"
        PhoneGlobalAction.RECENTS -> "recents"
        PhoneGlobalAction.NOTIFICATIONS -> "notifications"
        PhoneGlobalAction.QUICK_SETTINGS -> "quick_settings"
        PhoneGlobalAction.LOCK_SCREEN -> "lock_screen"
        PhoneGlobalAction.DISMISS_NOTIFICATION_SHADE -> "dismiss_notification_shade"
        PhoneGlobalAction.MEDIA_PLAY_PAUSE -> "media_play_pause"
    }
}

class PhoneRpcDispatcher internal constructor(
    private val scope: CoroutineScope,
    private val connectionState: StateFlow<WsConnectionState>,
    private val enrollmentState: StateFlow<EnrollmentState>,
    private val isAccessibilityConnected: StateFlow<Boolean>,
    private val isNotificationListenerConnected: StateFlow<Boolean>,
    private val isKeyguardLocked: () -> Boolean,
    private val sendPresence: (NodePresence) -> Boolean,
    private val sendRpcResponse: (String, NodeRpcResult) -> Boolean,
    private val actionHandler: PhoneActionHandler,
    private val monitor: PhoneControlMonitor,
    private val hasNotificationPermission: () -> Boolean = { false },
    private val onOpeningExternalUi: () -> Unit = {},
) {
    constructor(
        scope: CoroutineScope,
        wsClient: HeyComputerWsClient,
        enrollmentState: StateFlow<EnrollmentState>,
        isAccessibilityConnected: StateFlow<Boolean>,
        isNotificationListenerConnected: StateFlow<Boolean>,
        isKeyguardLocked: () -> Boolean,
        actionHandler: PhoneActionHandler,
        monitor: PhoneControlMonitor,
        hasNotificationPermission: () -> Boolean = { false },
        onOpeningExternalUi: () -> Unit = {},
    ) : this(
        scope = scope,
        connectionState = wsClient.connectionState,
        enrollmentState = enrollmentState,
        isAccessibilityConnected = isAccessibilityConnected,
        isNotificationListenerConnected = isNotificationListenerConnected,
        isKeyguardLocked = isKeyguardLocked,
        sendPresence = wsClient::sendNodePresence,
        sendRpcResponse = wsClient::sendNodeRpcResponse,
        actionHandler = actionHandler,
        monitor = monitor,
        hasNotificationPermission = hasNotificationPermission,
        onOpeningExternalUi = onOpeningExternalUi,
    )

    init {
        scope.launch {
            combine(
                connectionState,
                enrollmentState.map { it.remoteControlEnabled }.distinctUntilChanged(),
                isAccessibilityConnected,
                isNotificationListenerConnected,
            ) { conn, _, _, _ -> conn is WsConnectionState.Connected }
                .collect { connected ->
                    if (connected) {
                        publishPresenceNow()
                    }
                }
        }
    }

    fun buildPresence(): NodePresence {
        val enabled = enrollmentState.value.remoteControlEnabled
        val notifyEnabled = hasNotificationPermission()
        val capabilities = if (!enabled) {
            NodeCapabilities(phoneNotify = notifyEnabled)
        } else {
            NodeCapabilities(
                clipboardCopy = true,
                openUrl = true,
                phoneClock = true,
                phoneDevice = true,
                phoneNotifications = isNotificationListenerConnected.value,
                phoneUi = isAccessibilityConnected.value,
                phoneNotify = notifyEnabled,
            )
        }
        return NodePresence(
            locked = isKeyguardLocked(),
            capabilities = capabilities,
        )
    }

    fun publishPresenceNow(): Boolean {
        if (connectionState.value !is WsConnectionState.Connected) return false
        return sendPresence(buildPresence())
    }

    fun handleRpc(rpcId: String, rpc: NodeRpc) {
        scope.launch {
            val result = executeRpc(rpc)
            if (!sendRpcResponse(rpcId, result)) {
                // Socket disconnected or not yet ready; server-side RPC timeout handles expiry.
            }
        }
    }

    private suspend fun executeRpc(rpc: NodeRpc): NodeRpcResult {
        if (!enrollmentState.value.remoteControlEnabled) {
            return NodeRpcResult.Error(
                code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                message = "Remote phone control is disabled on this device",
            )
        }

        return try {
            when (rpc) {
                is NodeRpc.PhoneClock -> {
                    if (!isAuthorizedHumanTurn(rpc.auth)) {
                        unauthorizedLaneError()
                    } else if (monitor.isStopped(rpc.auth.turnId)) {
                        stoppedError()
                    } else if (
                        rpc.action is PhoneClockAction.Stopwatch &&
                        !isAccessibilityConnected.value
                    ) {
                        NodeRpcResult.Error(
                            code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                            message = "Accessibility Service must be enabled for stopwatch control",
                        )
                    } else {
                        monitor.during(rpc.auth, rpc.action) { actionHandler.handleClock(rpc.action) }
                    }
                }

                is NodeRpc.PhoneDevice -> {
                    if (!isAuthorizedHumanTurn(rpc.auth)) {
                        unauthorizedLaneError()
                    } else if (monitor.isStopped(rpc.auth.turnId)) {
                        stoppedError()
                    } else {
                        monitor.during(rpc.auth, rpc.action) { actionHandler.handleDevice(rpc.action) }
                    }
                }

                is NodeRpc.PhoneNotifications -> {
                    if (!isAuthorizedHumanTurn(rpc.auth)) {
                        unauthorizedLaneError()
                    } else if (monitor.isStopped(rpc.auth.turnId)) {
                        stoppedError()
                    } else if (!isNotificationListenerConnected.value) {
                        NodeRpcResult.Error(
                            code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                            message = "Notification Listener access must be enabled for notification control",
                        )
                    } else {
                        actionHandler.handleNotification(rpc.action)
                    }
                }

                is NodeRpc.PhoneUi -> {
                    if (!isAuthorizedHumanTurn(rpc.auth)) {
                        unauthorizedLaneError()
                    } else if (monitor.isStopped(rpc.auth.turnId)) {
                        stoppedError()
                    } else if (!isAccessibilityConnected.value) {
                        NodeRpcResult.Error(
                            code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                            message = "Accessibility Service must be enabled for UI control",
                        )
                    } else when (val uiAction = rpc.action) {
                        is PhoneUiAction.Batch -> {
                            actionHandler.handleUiBatch(
                                action = uiAction,
                                isStopped = { monitor.isStopped(rpc.auth.turnId) },
                                runStep = { step, block ->
                                    monitor.duringBatchStep(rpc.auth, step) {
                                        if (!monitor.isStopped(rpc.auth.turnId)) block()
                                    }
                                },
                            )
                        }

                        is PhoneUiAction.ScrollCollect -> {
                            monitor.during(rpc.auth, uiAction) {
                                val result = if (monitor.isStopped(rpc.auth.turnId)) {
                                    null
                                } else {
                                    actionHandler.handleUiScrollCollect(
                                        action = uiAction,
                                        isStopped = { monitor.isStopped(rpc.auth.turnId) },
                                        onSwipe = { start, end, durationMs ->
                                            monitor.pulseSwipe(rpc.auth, start, end, durationMs)
                                        },
                                    )
                                }
                                if (result == null || monitor.isStopped(rpc.auth.turnId)) stoppedError() else result
                            }
                        }

                        is PhoneUiAction.GesturePath -> {
                            monitor.during(rpc.auth, uiAction) {
                                val result = if (monitor.isStopped(rpc.auth.turnId)) {
                                    null
                                } else {
                                    actionHandler.handleUiGesturePath(
                                        action = uiAction,
                                        isStopped = { monitor.isStopped(rpc.auth.turnId) },
                                        onStroke = { primary, secondary, holdStartMs, durationMs, holdEndMs, isFirst ->
                                            if (!isFirst) {
                                                monitor.pulseGestureStroke(
                                                    auth = rpc.auth,
                                                    path = primary,
                                                    secondaryPath = secondary,
                                                    holdStartMs = holdStartMs,
                                                    durationMs = durationMs,
                                                    holdEndMs = holdEndMs,
                                                )
                                            }
                                        },
                                    )
                                }
                                if (result == null || monitor.isStopped(rpc.auth.turnId)) stoppedError() else result
                            }
                        }

                        else -> {
                            monitor.during(rpc.auth, uiAction) {
                                // It may have been stopped between the look and the tap, or in the middle of a gesture.
                                val result =
                                    if (monitor.isStopped(rpc.auth.turnId)) null else actionHandler.handleUi(uiAction)
                                if (result == null || monitor.isStopped(rpc.auth.turnId)) stoppedError() else result
                            }
                        }
                    }
                }

                is NodeRpc.ClipboardCopy -> actionHandler.handleClipboardCopy(rpc.text)

                is NodeRpc.OpenUrl -> {
                    onOpeningExternalUi()
                    actionHandler.handleOpenUrl(rpc.url)
                }

                is NodeRpc.Unknown -> NodeRpcResult.Error(
                    code = NodeErrorCode.UNSUPPORTED_CAPABILITY,
                    message = "Unsupported RPC kind: ${rpc.kind}",
                )
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            NodeRpcResult.Error(
                code = NodeErrorCode.FAILED,
                message = e.message?.takeIf { it.isNotBlank() } ?: e.javaClass.simpleName,
            )
        }
    }

    private fun isAuthorizedHumanTurn(auth: NodeExecAuth): Boolean =
        auth.actor == Actor.HUMAN && auth.lane == Lane.THREAD && auth.turnId > 0L

    private fun stoppedError(): NodeRpcResult.Error = NodeRpcResult.Error(
        code = NodeErrorCode.FAILED,
        message = "The owner took the phone back and stopped this turn. Do not try again.",
    )

    private fun unauthorizedLaneError(): NodeRpcResult.Error = NodeRpcResult.Error(
        code = NodeErrorCode.UNAUTHORIZED_LANE,
        message = "Phone action requires an interactive human thread turn (SEC-4)",
    )
}
