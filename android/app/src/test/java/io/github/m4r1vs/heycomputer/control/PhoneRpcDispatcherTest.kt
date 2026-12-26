package io.github.m4r1vs.heycomputer.control

import io.github.m4r1vs.heycomputer.data.EnrollmentState
import io.github.m4r1vs.heycomputer.net.WsConnectionState
import io.github.m4r1vs.heycomputer.wire.Actor
import io.github.m4r1vs.heycomputer.wire.DeviceRole
import io.github.m4r1vs.heycomputer.wire.GesturePoint
import io.github.m4r1vs.heycomputer.wire.GestureStroke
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

    @Test
    fun denseListTreePruningCollapsesWrappersAndDuplicateLabels() {
        fun node(
            idx: Int,
            viewId: String? = null,
            cls: String = "android.widget.LinearLayout",
            text: String? = null,
            desc: String? = null,
            left: Int = 0,
            top: Int = 520,
            right: Int = 1440,
            bottom: Int = 772,
            click: Boolean = false,
            longClick: Boolean = false,
            scroll: Boolean = false,
        ) = io.github.m4r1vs.heycomputer.accessibility.UiNodeSnapshot(
            index = idx,
            viewId = viewId,
            className = cls,
            text = text,
            contentDesc = desc,
            hintText = null,
            left = left,
            top = top,
            right = right,
            bottom = bottom,
            clickable = click,
            longClickable = longClick,
            editable = false,
            scrollable = scroll,
            checked = null,
            checkable = false,
            focused = false,
            enabled = true,
        )

        // Synthetic 8-node Instagram row: outer LinearLayout + same-bounds #follow_list_container,
        // FrameLayout avatar + duplicate-desc ImageView, username, subtitle, button, options icon.
        val candidates = listOf(
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(0, click = true),
                parentIdx = null,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(1, viewId = "com.instagram.android:id/follow_list_container", click = true),
                parentIdx = 0,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(2, viewId = "com.instagram.android:id/follow_list_user_imageview", cls = "android.widget.FrameLayout", desc = "Profile photo", left = 56, top = 530, right = 287, bottom = 761, click = true, longClick = true),
                parentIdx = 1,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(3, viewId = "com.instagram.android:id/follow_list_user_imageview", cls = "android.widget.ImageView", desc = "Profile photo", left = 73, top = 547, right = 269, bottom = 743),
                parentIdx = 2,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(4, viewId = "com.instagram.android:id/follow_list_username", cls = "android.widget.TextView", text = "alice", left = 329, top = 583, right = 643, bottom = 639),
                parentIdx = 1,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(5, viewId = "com.instagram.android:id/follow_list_subtitle", cls = "android.widget.TextView", text = "Alice", left = 329, top = 639, right = 439, bottom = 695),
                parentIdx = 1,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(6, viewId = "com.instagram.android:id/follow_list_row_large_follow_button", cls = "android.widget.TextView", text = "Following", desc = "Following alice", left = 908, top = 590, right = 1300, bottom = 702, click = true),
                parentIdx = 1,
            ),
            io.github.m4r1vs.heycomputer.accessibility.TreeCandidate(
                node(7, cls = "android.widget.ImageView", desc = "Options", left = 1300, top = 576, right = 1440, bottom = 716, click = true),
                parentIdx = 1,
            ),
        )

        val (pruned, truncated) = io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.pruneCandidates(
            candidates,
            limit = 120,
        )
        assertFalse(truncated)
        // Dropped outer wrapper (merged #follow_list_container onto index 0) and duplicate avatar ImageView.
        assertEquals(6, pruned.size)
        assertEquals("com.instagram.android:id/follow_list_container", pruned[0].snapshot.viewId)
        assertTrue(pruned[0].snapshot.clickable)
        assertEquals("Profile photo", pruned[1].snapshot.contentDesc)
        assertEquals("alice", pruned[2].snapshot.text)
        assertEquals("Alice", pruned[3].snapshot.text)
        assertEquals("Following", pruned[4].snapshot.text)
        assertEquals("Options", pruned[5].snapshot.contentDesc)
    }

    @Test
    fun scrollCollectMergesUpgradesPartialRowsAndStopsAtMarker() {
        val collected = mutableListOf<List<String>>()
        val seen = HashSet<List<String>>()

        // Screen 1 ends with a clipped partial row `["charlie", "", "Follow Back"]` (subtitle clipped off bottom)
        // plus a normal user with legitimately blank subtitle `["nodisplay", "", "Following"]`.
        val added1 = io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.mergeCollectedRows(
            collected,
            seen,
            listOf(
                listOf("alice", "Alice", "Following"),
                listOf("bob", "Bob", "Following"),
                listOf("nodisplay", "", "Following"),
                listOf("charlie", "", "Follow Back"),
            ),
        )
        assertEquals(4, added1)

        // Screen 2 starts with:
        // - top-clipped positional empty-username remnant `["", "Bob", "Following"]` (suppressed!)
        // - top-clipped button-only remnant `["", "", "Following"]` (suppressed!)
        // - distinct blank-subtitle user `["otherblank", "", "Following"]` (NOT suppressed!)
        // - full `["charlie", "Charlie", "Follow Back"]` (upgrades `["charlie", "", "Follow Back"]` in place!)
        // - new `["dave", "Dave", "Following"]`
        val added2 = io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.mergeCollectedRows(
            collected,
            seen,
            listOf(
                listOf("", "Bob", "Following"),
                listOf("", "", "Following"),
                listOf("Bob", "Following"),
                listOf("Following"),
                listOf("charlie", "Charlie", "Follow Back"),
                listOf("otherblank", "", "Following"),
                listOf("dave", "Dave", "Following"),
            ),
        )
        assertEquals(3, added2)
        assertEquals(
            listOf(
                listOf("alice", "Alice", "Following"),
                listOf("bob", "Bob", "Following"),
                listOf("nodisplay", "", "Following"),
                listOf("charlie", "Charlie", "Follow Back"),
                listOf("otherblank", "", "Following"),
                listOf("dave", "Dave", "Following"),
            ),
            collected,
        )

        // Overlap detection matches exact and partial positional rows, and detects disjoint jumps.
        assertTrue(
            io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.screensOverlap(
                listOf(listOf("alice", "Alice", "Following"), listOf("bob", "Bob", "Following")),
                listOf(listOf("", "Bob", "Following"), listOf("charlie", "Charlie", "Following")),
            ),
        )
        assertFalse(
            io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.screensOverlap(
                listOf(listOf("alice", "Alice", "Following"), listOf("bob", "Bob", "Following")),
                listOf(listOf("dave", "Dave", "Following"), listOf("eve", "Eve", "Following")),
            ),
        )

        // Flat row clustering groups stacked left-column lines + right-column badge in reading order
        // and stops cleanly before stopWhenText marker.
        val (flatRows, hitMarker) = io.github.m4r1vs.heycomputer.accessibility.HarnessAccessibilityService.clusterFlatNodesIntoRows(
            listOf(
                io.github.m4r1vs.heycomputer.accessibility.FlatTextEntry(100, 140, 20, "eve"),
                io.github.m4r1vs.heycomputer.accessibility.FlatTextEntry(137, 175, 20, "Eve Display"),
                io.github.m4r1vs.heycomputer.accessibility.FlatTextEntry(110, 165, 400, "Following"),
                io.github.m4r1vs.heycomputer.accessibility.FlatTextEntry(240, 280, 20, "Suggested for you"),
                io.github.m4r1vs.heycomputer.accessibility.FlatTextEntry(340, 380, 20, "stranger"),
            ),
            stopWhenText = "suggested for you",
        )
        assertTrue(hitMarker)
        assertEquals(listOf(listOf("eve", "Eve Display", "Following")), flatRows)
    }

    @Test
    fun gesturePathEnforcesHumanTurnGateAndDispatchesHandler() = runTest {
        val dispatcherScope = CoroutineScope(StandardTestDispatcher(testScheduler) + SupervisorJob())
        val handler = RecordingPhoneActionHandler()
        val results = mutableListOf<Pair<String, NodeRpcResult>>()
        val dispatcher = PhoneRpcDispatcher(
            scope = dispatcherScope,
            connectionState = MutableStateFlow<WsConnectionState>(
                WsConnectionState.Connected(deviceId = "dev-1", role = DeviceRole.MOBILE),
            ),
            enrollmentState = MutableStateFlow(
                EnrollmentState(deviceId = "dev-1", remoteControlEnabled = true),
            ),
            isAccessibilityConnected = MutableStateFlow(true),
            isNotificationListenerConnected = MutableStateFlow(false),
            isKeyguardLocked = { false },
            sendPresence = { true },
            sendRpcResponse = { id, res -> results += id to res; true },
            actionHandler = handler,
            monitor = monitor(dispatcherScope),
        )
        val gesture = PhoneUiAction.GesturePath(
            strokes = listOf(
                GestureStroke(
                    points = listOf(GesturePoint(200, 1000), GesturePoint(800, 1000)),
                    holdStartMs = 500,
                    durationMs = 300,
                    holdEndMs = 150,
                ),
            ),
        )
        // Non-human lane must be rejected (SEC-4).
        dispatcher.handleRpc(
            "rpc-deny",
            NodeRpc.PhoneUi(
                action = gesture,
                auth = NodeExecAuth(turnId = 10L, conversationId = 1L, actor = Actor.AUTOMATED, lane = Lane.AUTOMATED),
            ),
        )
        advanceUntilIdle()
        assertEquals(NodeErrorCode.UNAUTHORIZED_LANE, (results.last().second as NodeRpcResult.Error).code)
        assertTrue(handler.calls.isEmpty())

        // Human thread turn executes handleUiGesturePath.
        dispatcher.handleRpc(
            "rpc-ok",
            NodeRpc.PhoneUi(
                action = gesture,
                auth = NodeExecAuth(turnId = 11L, conversationId = 2L, actor = Actor.HUMAN, lane = Lane.THREAD),
            ),
        )
        advanceUntilIdle()
        assertTrue(results.last().second is NodeRpcResult.PhoneJson)
        assertEquals(listOf("ui_gesture_path:1"), handler.calls)
        dispatcherScope.cancel()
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

        override suspend fun handleUiScrollCollect(
            action: PhoneUiAction.ScrollCollect,
            isStopped: () -> Boolean,
            onSwipe: (start: ScreenPoint, end: ScreenPoint, durationMs: Int) -> Unit,
        ): NodeRpcResult {
            calls += "ui_scroll_collect:${action.maxSwipes ?: 20}"
            return NodeRpcResult.PhoneJson(buildJsonObject { put("scroll_collect", true) })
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
            calls += "ui_gesture_path:${action.strokes.size}"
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
