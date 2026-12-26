package io.github.m4r1vs.heycomputer.control

import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wire.Actor
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.Lane
import io.github.m4r1vs.heycomputer.wire.NodeCapabilities
import io.github.m4r1vs.heycomputer.wire.NodeErrorCode
import io.github.m4r1vs.heycomputer.wire.NodeExecAuth
import io.github.m4r1vs.heycomputer.wire.NodePresence
import io.github.m4r1vs.heycomputer.wire.NodeRpc
import io.github.m4r1vs.heycomputer.wire.NodeRpcResult
import io.github.m4r1vs.heycomputer.wire.PhoneClockAction
import io.github.m4r1vs.heycomputer.wire.PhoneDeviceAction
import io.github.m4r1vs.heycomputer.wire.PhoneNotificationAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiAction
import io.github.m4r1vs.heycomputer.wire.PhoneUiStep
import io.github.m4r1vs.heycomputer.wire.StopwatchCommand
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PhoneRpcDispatcherTest {
    private val humanAuth = NodeExecAuth(
        turnId = 10L,
        conversationId = 2L,
        actor = Actor.HUMAN,
        lane = Lane.THREAD,
    )

    @Test
    fun killSwitchClearsPresenceCapabilitiesAndRejectsRpcs() = runTest {
        val connection = MutableStateFlow<WsConnectionState>(
            WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
        )
        val enrollment = MutableStateFlow(EnrollmentState(remoteControlEnabled = true))
        val a11y = MutableStateFlow(true)
        val notif = MutableStateFlow(true)
        val sentPresence = mutableListOf<NodePresence>()
        val sentResponses = mutableListOf<Pair<String, NodeRpcResult>>()
        val handler = RecordingPhoneActionHandler()
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        try {
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = connection,
                enrollmentState = enrollment,
                isAccessibilityConnected = a11y,
                isNotificationListenerConnected = notif,
                isKeyguardLocked = { false },
                sendPresence = { sentPresence += it; true },
                sendRpcResponse = { id, res -> sentResponses += id to res; true },
                actionHandler = handler,
                monitor = monitor(scope),
            )
            advanceUntilIdle()
            val enabledCaps = sentPresence.last().capabilities
            assertTrue(enabledCaps.phoneClock)
            assertTrue(enabledCaps.phoneDevice)
            assertTrue(enabledCaps.phoneNotifications)
            assertTrue(enabledCaps.phoneUi)
            assertTrue(enabledCaps.clipboardCopy)
            assertTrue(enabledCaps.openUrl)

            enrollment.value = enrollment.value.copy(remoteControlEnabled = false)
            advanceUntilIdle()
            assertEquals(NodeCapabilities(), sentPresence.last().capabilities)

            dispatcher.handleRpc(
                "rpc-kill",
                NodeRpc.PhoneClock(
                    action = PhoneClockAction.ShowAlarms,
                    auth = humanAuth,
                ),
            )
            dispatcher.handleRpc(
                "rpc-clip-kill",
                NodeRpc.ClipboardCopy(text = "secret"),
            )
            advanceUntilIdle()

            assertEquals(0, handler.calls.size)
            assertEquals(2, sentResponses.size)
            sentResponses.forEach { (_, result) ->
                val err = result as NodeRpcResult.Error
                assertEquals(NodeErrorCode.UNSUPPORTED_CAPABILITY, err.code)
            }
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun sec4RejectsAutomatedActorNonThreadLanesAndZeroTurnId() = runTest {
        val connection = MutableStateFlow<WsConnectionState>(
            WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
        )
        val enrollment = MutableStateFlow(EnrollmentState(remoteControlEnabled = true))
        val a11y = MutableStateFlow(true)
        val notif = MutableStateFlow(true)
        val sentResponses = mutableListOf<Pair<String, NodeRpcResult>>()
        val handler = RecordingPhoneActionHandler()
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        try {
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = connection,
                enrollmentState = enrollment,
                isAccessibilityConnected = a11y,
                isNotificationListenerConnected = notif,
                isKeyguardLocked = { false },
                sendPresence = { true },
                sendRpcResponse = { id, res -> sentResponses += id to res; true },
                actionHandler = handler,
                monitor = monitor(scope),
            )

            val badAuths = listOf(
                NodeExecAuth(turnId = 1L, conversationId = 1L, actor = Actor.AUTOMATED, lane = Lane.THREAD),
                NodeExecAuth(turnId = 1L, conversationId = 1L, actor = Actor.HUMAN, lane = Lane.AUTOMATED),
                NodeExecAuth(turnId = 1L, conversationId = 1L, actor = Actor.HUMAN, lane = Lane.CALLER),
                NodeExecAuth(turnId = 1L, conversationId = 1L, actor = Actor.HUMAN, lane = Lane.RESTRICTED),
                NodeExecAuth(turnId = 0L, conversationId = 1L, actor = Actor.HUMAN, lane = Lane.THREAD),
            )
            badAuths.forEachIndexed { idx, auth ->
                dispatcher.handleRpc(
                    "bad-$idx",
                    NodeRpc.PhoneDevice(action = PhoneDeviceAction.GetState, auth = auth),
                )
            }
            advanceUntilIdle()

            assertTrue(handler.calls.isEmpty())
            assertEquals(badAuths.size, sentResponses.size)
            sentResponses.forEach { (_, result) ->
                val err = result as NodeRpcResult.Error
                assertEquals(NodeErrorCode.UNAUTHORIZED_LANE, err.code)
            }
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun routesValidRpcsAndChecksServiceReadiness() = runTest {
        val connection = MutableStateFlow<WsConnectionState>(
            WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
        )
        val enrollment = MutableStateFlow(EnrollmentState(remoteControlEnabled = true))
        val a11y = MutableStateFlow(false)
        val notif = MutableStateFlow(false)
        val sentResponses = mutableListOf<Pair<String, NodeRpcResult>>()
        val handler = RecordingPhoneActionHandler()
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        try {
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = connection,
                enrollmentState = enrollment,
                isAccessibilityConnected = a11y,
                isNotificationListenerConnected = notif,
                isKeyguardLocked = { true },
                sendPresence = { true },
                sendRpcResponse = { id, res -> sentResponses += id to res; true },
                actionHandler = handler,
                monitor = monitor(scope),
            )

            val presence = dispatcher.buildPresence()
            assertTrue(presence.locked)
            assertFalse(presence.capabilities.phoneUi)
            assertFalse(presence.capabilities.phoneNotifications)

            // Services disabled -> UNSUPPORTED_CAPABILITY
            dispatcher.handleRpc(
                "stopwatch-off",
                NodeRpc.PhoneClock(
                    action = PhoneClockAction.Stopwatch(StopwatchCommand.STATUS),
                    auth = humanAuth,
                ),
            )
            dispatcher.handleRpc(
                "notif-off",
                NodeRpc.PhoneNotifications(
                    action = PhoneNotificationAction.DismissAll,
                    auth = humanAuth,
                ),
            )
            dispatcher.handleRpc(
                "ui-off",
                NodeRpc.PhoneUi(
                    action = PhoneUiAction.CaptureTree(),
                    auth = humanAuth,
                ),
            )
            advanceUntilIdle()
            assertTrue(handler.calls.isEmpty())
            assertEquals(
                listOf(
                    NodeErrorCode.UNSUPPORTED_CAPABILITY,
                    NodeErrorCode.UNSUPPORTED_CAPABILITY,
                    NodeErrorCode.UNSUPPORTED_CAPABILITY,
                ),
                sentResponses.map { (it.second as NodeRpcResult.Error).code },
            )

            // Enable services and verify all 6 RPC types route cleanly
            sentResponses.clear()
            a11y.value = true
            notif.value = true
            dispatcher.handleRpc(
                "r-clock",
                NodeRpc.PhoneClock(action = PhoneClockAction.ShowTimers, auth = humanAuth),
            )
            dispatcher.handleRpc(
                "r-dev",
                NodeRpc.PhoneDevice(action = PhoneDeviceAction.GetState, auth = humanAuth),
            )
            dispatcher.handleRpc(
                "r-notif",
                NodeRpc.PhoneNotifications(action = PhoneNotificationAction.DismissAll, auth = humanAuth),
            )
            dispatcher.handleRpc(
                "r-ui",
                NodeRpc.PhoneUi(action = PhoneUiAction.CaptureTree(), auth = humanAuth),
            )
            dispatcher.handleRpc("r-clip", NodeRpc.ClipboardCopy(text = "hi"))
            dispatcher.handleRpc("r-url", NodeRpc.OpenUrl(url = "https://example.com"))
            advanceUntilIdle()

            assertEquals(
                listOf("clock", "device", "notification", "ui", "clipboard", "open_url"),
                handler.calls,
            )
            assertEquals(6, sentResponses.size)
            assertTrue(sentResponses.all { it.second !is NodeRpcResult.Error })
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun advertisesPhoneNotifyIndependentlyOfRemoteControlKillSwitch() = runTest {
        val connection = MutableStateFlow<WsConnectionState>(
            WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
        )
        val enrollment = MutableStateFlow(EnrollmentState(remoteControlEnabled = false))
        val a11y = MutableStateFlow(true)
        val notif = MutableStateFlow(true)
        var notifyPerm = true
        val sentPresence = mutableListOf<NodePresence>()
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        try {
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = connection,
                enrollmentState = enrollment,
                isAccessibilityConnected = a11y,
                isNotificationListenerConnected = notif,
                isKeyguardLocked = { false },
                sendPresence = { sentPresence += it; true },
                sendRpcResponse = { _, _ -> true },
                actionHandler = RecordingPhoneActionHandler(),
                monitor = monitor(scope),
                hasNotificationPermission = { notifyPerm },
            )
            advanceUntilIdle()

            val capsWhenControlOff = sentPresence.last().capabilities
            assertTrue(capsWhenControlOff.phoneNotify)
            assertFalse(capsWhenControlOff.phoneClock)
            assertFalse(capsWhenControlOff.phoneDevice)
            assertFalse(capsWhenControlOff.phoneNotifications)
            assertFalse(capsWhenControlOff.phoneUi)
            assertFalse(capsWhenControlOff.clipboardCopy)
            assertFalse(capsWhenControlOff.openUrl)

            notifyPerm = false
            assertEquals(NodeCapabilities(), dispatcher.buildPresence().capabilities)

            enrollment.value = enrollment.value.copy(remoteControlEnabled = true)
            notifyPerm = true
            advanceUntilIdle()
            val capsWhenBothOn = sentPresence.last().capabilities
            assertTrue(capsWhenBothOn.phoneNotify)
            assertTrue(capsWhenBothOn.phoneClock)
            assertTrue(capsWhenBothOn.phoneDevice)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun gestureThatWasStoppedInTheMiddleIsNoSuccess() = runTest {
        val sentResponses = mutableListOf<NodeRpcResult>()
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        val slow = object : PhoneActionHandler by RecordingPhoneActionHandler() {
            override suspend fun handleUi(action: PhoneUiAction): NodeRpcResult {
                delay(1_000)
                return NodeRpcResult.Ok
            }
        }
        try {
            val monitor = monitor(scope)
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = MutableStateFlow(
                    WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
                ),
                enrollmentState = MutableStateFlow(EnrollmentState(remoteControlEnabled = true)),
                isAccessibilityConnected = MutableStateFlow(true),
                isNotificationListenerConnected = MutableStateFlow(true),
                isKeyguardLocked = { false },
                sendPresence = { true },
                sendRpcResponse = { _, res -> sentResponses += res; true },
                actionHandler = slow,
                monitor = monitor,
            )
            dispatcher.handleRpc("swipe", NodeRpc.PhoneUi(PhoneUiAction.Swipe(1, 900, 1, 2, 1_000), humanAuth))
            advanceTimeBy(PhoneControlMonitor.LOOK_AHEAD_MS + 500)
            monitor.stop()
            advanceTimeBy(1_000)
            assertEquals(NodeErrorCode.FAILED, (sentResponses.single() as NodeRpcResult.Error).code)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun stoppedTurnDoesNothingMoreWhileOthersDo() = runTest {
        val sentResponses = mutableListOf<Pair<String, NodeRpcResult>>()
        val handler = RecordingPhoneActionHandler()
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        try {
            val monitor = monitor(scope)
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = MutableStateFlow(
                    WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
                ),
                enrollmentState = MutableStateFlow(EnrollmentState(remoteControlEnabled = true)),
                isAccessibilityConnected = MutableStateFlow(true),
                isNotificationListenerConnected = MutableStateFlow(true),
                isKeyguardLocked = { false },
                sendPresence = { true },
                sendRpcResponse = { id, res -> sentResponses += id to res; true },
                actionHandler = handler,
                monitor = monitor,
            )
            dispatcher.handleRpc("tap", NodeRpc.PhoneUi(PhoneUiAction.Tap(1, 2), humanAuth))
            // The eyes look at the place already, and the finger is not there yet.
            advanceTimeBy(PhoneControlMonitor.LOOK_AHEAD_MS / 2)
            monitor.stop()
            advanceTimeBy(PhoneControlMonitor.LOOK_AHEAD_MS)
            for ((id, rpc) in listOf(
                "ui" to NodeRpc.PhoneUi(PhoneUiAction.CaptureTree(), humanAuth),
                "device" to NodeRpc.PhoneDevice(PhoneDeviceAction.GetState, humanAuth),
                "clock" to NodeRpc.PhoneClock(PhoneClockAction.ShowAlarms, humanAuth),
                "notifications" to NodeRpc.PhoneNotifications(PhoneNotificationAction.DismissAll, humanAuth),
            )) {
                dispatcher.handleRpc(id, rpc)
            }
            advanceTimeBy(1)
            assertTrue(handler.calls.isEmpty())
            assertEquals(listOf("tap", "ui", "device", "clock", "notifications"), sentResponses.map { it.first })
            assertTrue(sentResponses.all { (it.second as NodeRpcResult.Error).code == NodeErrorCode.FAILED })

            dispatcher.handleRpc(
                "next",
                NodeRpc.PhoneDevice(PhoneDeviceAction.GetState, humanAuth.copy(turnId = 11L)),
            )
            advanceTimeBy(1)
            assertEquals(1, handler.calls.size)
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun batchRoutesThroughMonitorAndOpenUrlDismissesAssistantOverlay() = runTest {
        val connection = MutableStateFlow<WsConnectionState>(
            WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
        )
        val enrollment = MutableStateFlow(EnrollmentState(remoteControlEnabled = true))
        val a11y = MutableStateFlow(true)
        val notif = MutableStateFlow(false)
        val sentResponses = mutableListOf<Pair<String, NodeRpcResult>>()
        val handler = RecordingPhoneActionHandler()
        var dismissedCount = 0
        val scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        try {
            val dispatcher = PhoneRpcDispatcher(
                scope = scope,
                connectionState = connection,
                enrollmentState = enrollment,
                isAccessibilityConnected = a11y,
                isNotificationListenerConnected = notif,
                isKeyguardLocked = { false },
                sendPresence = { true },
                sendRpcResponse = { id, res -> sentResponses += id to res; true },
                actionHandler = handler,
                monitor = monitor(scope),
                onOpeningExternalUi = { dismissedCount++ },
            )
            dispatcher.handleRpc("url-1", NodeRpc.OpenUrl("https://krillion.io"))
            dispatcher.handleRpc(
                "batch-1",
                NodeRpc.PhoneUi(
                    action = PhoneUiAction.Batch(
                        steps = listOf(
                            PhoneUiStep.TapNode(index = 2),
                            PhoneUiStep.HideKeyboard,
                            PhoneUiStep.CaptureTree(),
                        ),
                    ),
                    auth = humanAuth,
                ),
            )
            advanceUntilIdle()
            assertEquals(1, dismissedCount)
            assertEquals(listOf("open_url", "ui_batch:3"), handler.calls)
            assertEquals(2, sentResponses.size)
            assertTrue(sentResponses.all { it.second !is NodeRpcResult.Error })
        } finally {
            scope.cancel()
        }
    }

    @Test
    fun waitForUiCriteriaMatchesTextAnyAbsentHintAndIme() {
        val tree = io.github.m4r1vs.heycomputer.accessibility.ScreenTreeResult(
            packageName = "com.brave.browser",
            screenWidth = 1440,
            screenHeight = 3120,
            imeVisible = true,
            truncated = false,
            nodes = listOf(
                io.github.m4r1vs.heycomputer.accessibility.UiNodeSnapshot(
                    index = 0,
                    viewId = null,
                    className = "android.widget.EditText",
                    text = null,
                    contentDesc = null,
                    hintText = "Type answer...",
                    left = 100,
                    top = 100,
                    right = 900,
                    bottom = 220,
                    clickable = true,
                    longClickable = false,
                    editable = true,
                    scrollable = false,
                    checked = null,
                    checkable = false,
                    focused = true,
                    enabled = true,
                ),
                io.github.m4r1vs.heycomputer.accessibility.UiNodeSnapshot(
                    index = 1,
                    viewId = null,
                    className = "android.widget.Button",
                    text = "DESCEND ▼",
                    contentDesc = null,
                    hintText = null,
                    left = 100,
                    top = 300,
                    right = 500,
                    bottom = 420,
                    clickable = true,
                    longClickable = false,
                    editable = false,
                    scrollable = false,
                    checked = null,
                    checkable = false,
                    focused = false,
                    enabled = true,
                ),
            ),
        )

        val match = io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.Companion::matchesWaitCriteria
        assertTrue(match(tree, "type answer", null, null, "com.brave.browser", true))
        assertTrue(match(tree, null, listOf("SURFACE", "descend"), "Loading", "com.brave.browser", true))
        assertFalse(match(tree, null, listOf("SURFACE", "corrects to"), null, null, null))
        assertFalse(match(tree, null, listOf("DESCEND"), "descend", null, null))
        assertFalse(match(tree, null, listOf("DESCEND"), null, null, false))
        assertFalse(match(tree, null, listOf("DESCEND"), null, "com.android.chrome", null))
    }

    private fun monitor(scope: CoroutineScope) = PhoneControlMonitor(
        scope = scope,
        follow = { emptyFlow() },
        cancelTurn = { Result.success(Unit) },
    )

    private class RecordingPhoneActionHandler : PhoneActionHandler {
        val calls = mutableListOf<String>()

        override suspend fun handleClock(action: PhoneClockAction): NodeRpcResult {
            calls += "clock"
            return NodeRpcResult.PhoneJson(buildJsonObject { put("ok", true) })
        }

        override suspend fun handleDevice(action: PhoneDeviceAction): NodeRpcResult {
            calls += "device"
            return NodeRpcResult.PhoneJson(buildJsonObject { put("ok", true) })
        }

        override suspend fun handleNotification(action: PhoneNotificationAction): NodeRpcResult {
            calls += "notification"
            return NodeRpcResult.Ok
        }

        override suspend fun handleUi(action: PhoneUiAction): NodeRpcResult {
            calls += "ui"
            return NodeRpcResult.PhoneJson(buildJsonObject { put("ok", true) })
        }

        override suspend fun handleUiBatch(
            action: PhoneUiAction.Batch,
            isStopped: () -> Boolean,
            runStep: suspend (PhoneUiStep, suspend () -> Unit) -> Unit,
        ): NodeRpcResult {
            calls += "ui_batch:${action.steps.size}"
            for (step in action.steps) {
                runStep(step) {}
            }
            return NodeRpcResult.PhoneJson(buildJsonObject { put("ok", true) })
        }

        override suspend fun handleClipboardCopy(text: String): NodeRpcResult {
            calls += "clipboard"
            return NodeRpcResult.Ok
        }

        override suspend fun handleOpenUrl(url: String): NodeRpcResult {
            calls += "open_url"
            return NodeRpcResult.Ok
        }
    }
}
