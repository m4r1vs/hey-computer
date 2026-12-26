package io.github.m4r1vs.heycomputer.accessibility

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.media.AudioManager
import android.os.Bundle
import android.os.SystemClock
import android.util.Base64
import android.view.Display
import android.view.KeyEvent
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import io.github.m4r1vs.heycomputer.HeyComputerApp
import io.github.m4r1vs.heycomputer.control.ScreenPoint
import java.io.ByteArrayOutputStream
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import kotlin.coroutines.resume
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

data class UiNodeSnapshot(
    val index: Int,
    val viewId: String?,
    val className: String?,
    val text: String?,
    val contentDesc: String?,
    val hintText: String? = null,
    val left: Int,
    val top: Int,
    val right: Int,
    val bottom: Int,
    val clickable: Boolean,
    val longClickable: Boolean,
    val editable: Boolean,
    val scrollable: Boolean,
    val checked: Boolean?,
    val checkable: Boolean,
    val focused: Boolean = false,
    val enabled: Boolean,
)

data class ScreenTreeResult(
    val packageName: String?,
    val screenWidth: Int,
    val screenHeight: Int,
    val nodes: List<UiNodeSnapshot>,
    val truncated: Boolean,
    val imeVisible: Boolean = false,
)

data class WaitForUiResult(
    val tree: ScreenTreeResult,
    val matched: Boolean,
)

data class UiOpResult(
    val ok: Boolean,
    val error: String? = null,
    val submitted: Boolean? = null,
    val wasVisible: Boolean? = null,
    val dismissed: Boolean? = null,
)

data class ScreenshotCapture(
    val mimeType: String,
    val dataBase64: String,
    val width: Int,
    val height: Int,
    val screenWidth: Int,
    val screenHeight: Int,
    val packageName: String?,
)

class HarnessAccessibilityService : AccessibilityService() {
    companion object {
        @Volatile
        var instance: HarnessAccessibilityService? = null

        private val _isConnected = MutableStateFlow(false)
        val isConnected: StateFlow<Boolean> = _isConnected.asStateFlow()

        private val _currentPackageName = MutableStateFlow<String?>(null)
        val currentPackageName: StateFlow<String?> = _currentPackageName.asStateFlow()

        var onConnectionChanged: (() -> Unit)? = null

        private const val MAX_PARENT_CLIMB = 20
        private const val MAX_TREE_NODES = 300
        private const val SCREENSHOT_TIMEOUT_MS = 5_000L
        private const val MIN_WAIT_MS = 100L
        private const val MAX_WAIT_MS = 15_000L
        private const val EVENT_POLL_INTERVAL_MS = 150L
        private const val HIDE_KEYBOARD_TIMEOUT_MS = 600L
        private const val HIDE_KEYBOARD_POLL_MS = 60L
        private const val DEFAULT_SETTLE_MS = 200L
        private const val MAX_SETTLE_MS = 5_000L

        internal fun matchesWaitCriteria(
            tree: ScreenTreeResult,
            textContains: String? = null,
            textAny: List<String>? = null,
            textAbsent: String? = null,
            packageName: String? = null,
            imeVisible: Boolean? = null,
        ): Boolean {
            fun containsNeedle(needle: String): Boolean = tree.nodes.any { node ->
                node.text?.contains(needle, ignoreCase = true) == true ||
                    node.contentDesc?.contains(needle, ignoreCase = true) == true ||
                    node.hintText?.contains(needle, ignoreCase = true) == true
            }

            val expectedPackage = packageName?.trim()?.takeIf { it.isNotEmpty() }
            if (expectedPackage != null && tree.packageName != expectedPackage) return false

            if (imeVisible != null && tree.imeVisible != imeVisible) return false

            val expectedText = textContains?.trim()?.takeIf { it.isNotEmpty() }
            if (expectedText != null && !containsNeedle(expectedText)) return false

            val anyNeedles = textAny
                ?.mapNotNull { it.trim().takeIf(String::isNotEmpty) }
                .orEmpty()
            if (anyNeedles.isNotEmpty() && anyNeedles.none(::containsNeedle)) return false

            val forbidden = textAbsent?.trim()?.takeIf { it.isNotEmpty() }
            if (forbidden != null && containsNeedle(forbidden)) return false

            return true
        }
    }

    private val activeNodes = ConcurrentHashMap<Int, AccessibilityNodeInfo>()
    private val treeLock = Any()
    private var controlOverlay: ControlOverlay? = null
    private val eventFlow = MutableSharedFlow<Unit>(
        extraBufferCapacity = 16,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        _isConnected.value = true
        // Touching container warms the WebSocket connection when the service binds.
        val container = (applicationContext as? HeyComputerApp)?.container
        controlOverlay?.stop()
        controlOverlay = container?.let { ControlOverlay(this, it.phoneControlMonitor, it.hapticController).apply { start() } }
        onConnectionChanged?.invoke()
    }

    override fun onUnbind(intent: Intent?): Boolean {
        disconnect()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        disconnect()
        super.onDestroy()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event == null) return
        if (event.eventType == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED && event.packageName != null) {
            _currentPackageName.value = event.packageName.toString()
        }
        eventFlow.tryEmit(Unit)
    }

    override fun onInterrupt() = Unit

    private fun disconnect() {
        controlOverlay?.stop()
        controlOverlay = null
        val wasConnected = instance === this || _isConnected.value
        if (instance === this) {
            instance = null
        }
        _isConnected.value = false
        _currentPackageName.value = null
        synchronized(treeLock) {
            activeNodes.clear()
        }
        if (wasConnected) {
            onConnectionChanged?.invoke()
        }
    }

    fun isImeVisible(): Boolean = runCatching {
        windows?.any { it.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD } == true
    }.getOrDefault(false)

    /**
     * Picks the best active application root. If `rootInActiveWindow` belongs
     * to our own assistant overlay (a non-application window) while another
     * app window is active underneath, fall back to that application window so
     * a racing bottom-sheet dismiss does not hide the target app.
     */
    private fun resolveTargetRoot(): AccessibilityNodeInfo? {
        val active = rootInActiveWindow
        val allWindows = runCatching { windows }.getOrNull().orEmpty()
        if (active != null && active.packageName?.toString() == packageName) {
            val activeWin = allWindows.firstOrNull { it.isActive }
            if (activeWin != null && activeWin.type != AccessibilityWindowInfo.TYPE_APPLICATION) {
                val underApp = allWindows
                    .filter { it.type == AccessibilityWindowInfo.TYPE_APPLICATION }
                    .maxByOrNull { it.layer }
                    ?.root
                if (underApp != null && underApp.packageName?.toString() != packageName) {
                    return underApp
                }
            }
        }
        return active ?: allWindows
            .filter { it.type == AccessibilityWindowInfo.TYPE_APPLICATION }
            .maxByOrNull { it.layer }
            ?.root
    }

    fun captureScreenTree(
        maxNodes: Int = 120,
        includeNonInteractive: Boolean = false,
    ): ScreenTreeResult = synchronized(treeLock) {
        val (screenWidth, screenHeight) = readScreenDimensions()
        val imeVisible = isImeVisible()
        val limit = maxNodes.coerceIn(1, MAX_TREE_NODES)
        activeNodes.clear()

        val root = resolveTargetRoot()
            ?: return@synchronized ScreenTreeResult(
                packageName = _currentPackageName.value,
                screenWidth = screenWidth,
                screenHeight = screenHeight,
                nodes = emptyList(),
                truncated = false,
                imeVisible = imeVisible,
            )

        val pkg = root.packageName?.toString() ?: _currentPackageName.value
        val results = mutableListOf<UiNodeSnapshot>()
        val rect = Rect()
        var truncated = false

        fun traverse(node: AccessibilityNodeInfo) {
            if (results.size >= limit) {
                truncated = true
                return
            }
            if (!node.isVisibleToUser) return

            val text = node.text?.toString()?.takeIf { it.isNotEmpty() }
            val contentDesc = node.contentDescription?.toString()?.takeIf { it.isNotEmpty() }
            val hintText = node.hintText?.toString()?.takeIf { it.isNotEmpty() }
            val interactive = node.isClickable ||
                node.isLongClickable ||
                node.isEditable ||
                node.isScrollable ||
                node.isCheckable
            val keep = includeNonInteractive ||
                interactive ||
                !text.isNullOrBlank() ||
                !contentDesc.isNullOrBlank() ||
                !hintText.isNullOrBlank()

            if (keep) {
                node.getBoundsInScreen(rect)
                if (includeNonInteractive || !rect.isEmpty) {
                    val index = results.size
                    @Suppress("DEPRECATION")
                    val checkedState = if (node.isCheckable) node.isChecked else null
                    activeNodes[index] = node
                    results.add(
                        UiNodeSnapshot(
                            index = index,
                            viewId = node.viewIdResourceName,
                            className = node.className?.toString(),
                            text = text,
                            contentDesc = contentDesc,
                            hintText = hintText,
                            left = rect.left,
                            top = rect.top,
                            right = rect.right,
                            bottom = rect.bottom,
                            clickable = node.isClickable,
                            longClickable = node.isLongClickable,
                            editable = node.isEditable,
                            scrollable = node.isScrollable,
                            checked = checkedState,
                            checkable = node.isCheckable,
                            focused = node.isFocused,
                            enabled = node.isEnabled,
                        ),
                    )
                }
            }

            val childCount = node.childCount
            for (i in 0 until childCount) {
                if (results.size >= limit) {
                    truncated = true
                    return
                }
                val child = node.getChild(i) ?: continue
                traverse(child)
            }
        }

        traverse(root)

        ScreenTreeResult(
            packageName = pkg,
            screenWidth = screenWidth,
            screenHeight = screenHeight,
            nodes = results,
            truncated = truncated,
            imeVisible = imeVisible,
        )
    }

    suspend fun settleAndCapture(settleMs: Int? = null): ScreenTreeResult {
        val wait = (settleMs?.toLong() ?: DEFAULT_SETTLE_MS).coerceIn(0L, MAX_SETTLE_MS)
        if (wait > 0L) {
            delay(wait)
        }
        return withContext(Dispatchers.Main.immediate) { captureScreenTree() }
    }

    /** The middle of a node of the last tree that was captured. */
    fun centerOfNode(index: Int): ScreenPoint? {
        val rect = Rect()
        activeNodes[index]?.getBoundsInScreen(rect)
        return if (rect.isEmpty) null else ScreenPoint(rect.exactCenterX(), rect.exactCenterY())
    }

    private fun lookupRefreshedNode(index: Int): Pair<AccessibilityNodeInfo?, String?> {
        val node = activeNodes[index]
            ?: return null to "node index $index not found (last tree has ${activeNodes.size} nodes; call capture_tree first)"
        if (!node.refresh()) {
            val pkg = rootInActiveWindow?.packageName?.toString() ?: _currentPackageName.value
            return null to "node index $index is stale (screen changed; current package=$pkg)"
        }
        return node to null
    }

    suspend fun clickNode(index: Int, longClick: Boolean = false): Boolean =
        clickNodeDetailed(index, longClick).ok

    suspend fun clickNodeDetailed(index: Int, longClick: Boolean = false): UiOpResult {
        val (node, err) = lookupRefreshedNode(index)
        if (node == null) return UiOpResult(ok = false, error = err)
        val action = if (longClick) {
            AccessibilityNodeInfo.ACTION_LONG_CLICK
        } else {
            AccessibilityNodeInfo.ACTION_CLICK
        }

        var current: AccessibilityNodeInfo? = node
        var depth = 0
        while (current != null && depth < MAX_PARENT_CLIMB) {
            val matches = if (longClick) current.isLongClickable else current.isClickable
            if (matches && current.performAction(action)) {
                return UiOpResult(ok = true)
            }
            current = current.parent
            depth++
        }

        val rect = Rect()
        node.getBoundsInScreen(rect)
        if (rect.isEmpty) {
            return UiOpResult(ok = false, error = "node index $index has empty screen bounds")
        }
        val tapped = tapCoordinates(
            x = rect.exactCenterX(),
            y = rect.exactCenterY(),
            durationMs = if (longClick) 600L else 50L,
        )
        return if (tapped) {
            UiOpResult(ok = true)
        } else {
            UiOpResult(ok = false, error = "gesture fallback tap failed on node index $index")
        }
    }

    /**
     * Dispatches a real touch gesture at the refreshed bounds center of node
     * [index]. Works reliably on WebView/Chromium elements where accessibility
     * `ACTION_CLICK` can return true without firing JS pointer/click handlers.
     */
    suspend fun tapNodeDetailed(index: Int, longClick: Boolean = false): UiOpResult {
        val (node, err) = lookupRefreshedNode(index)
        if (node == null) return UiOpResult(ok = false, error = err)
        val rect = Rect()
        node.getBoundsInScreen(rect)
        if (rect.isEmpty) {
            return UiOpResult(ok = false, error = "node index $index has empty screen bounds")
        }
        val tapped = tapCoordinates(
            x = rect.exactCenterX(),
            y = rect.exactCenterY(),
            durationMs = if (longClick) 600L else 50L,
        )
        return if (tapped) {
            UiOpResult(ok = true)
        } else {
            UiOpResult(ok = false, error = "failed to tap node index $index at (${rect.exactCenterX().roundToInt()}, ${rect.exactCenterY().roundToInt()})")
        }
    }

    suspend fun setTextOnNodeDetailed(index: Int, text: String, submit: Boolean = false): UiOpResult {
        val (node, err) = lookupRefreshedNode(index)
        if (node == null) return UiOpResult(ok = false, error = err)
        if (!node.isEditable) {
            return UiOpResult(
                ok = false,
                error = "node index $index (${node.className}) is not editable",
            )
        }

        val args = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
        }
        node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
        var setOk = node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)

        // WebView/Chromium inputs sometimes reject ACTION_SET_TEXT until tapped/focused.
        if (!setOk) {
            val rect = Rect()
            node.getBoundsInScreen(rect)
            if (!rect.isEmpty) {
                tapCoordinates(rect.exactCenterX(), rect.exactCenterY(), durationMs = 40L)
            } else {
                node.performAction(AccessibilityNodeInfo.ACTION_CLICK)
            }
            delay(80L)
            if (node.refresh()) {
                node.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
                setOk = node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
            }
        }
        if (!setOk) {
            val pkg = rootInActiveWindow?.packageName?.toString() ?: _currentPackageName.value
            return UiOpResult(
                ok = false,
                error = "ACTION_SET_TEXT rejected on node index $index (package=$pkg, focused=${node.isFocused})",
            )
        }

        val submitted = if (submit) {
            node.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
        } else {
            null
        }
        return UiOpResult(ok = true, submitted = submitted)
    }

    /**
     * Dismisses the soft keyboard only when an IME window is actually visible.
     * Safe no-op when no keyboard is shown (never triggers unwanted app Back).
     */
    suspend fun hideKeyboardDetailed(): UiOpResult {
        if (!isImeVisible()) {
            return UiOpResult(ok = true, wasVisible = false, dismissed = false)
        }
        val dispatched = withContext(Dispatchers.Main.immediate) {
            performGlobalAction(GLOBAL_ACTION_BACK)
        }
        if (!dispatched) {
            return UiOpResult(ok = false, error = "failed to dispatch Back to hide keyboard", wasVisible = true, dismissed = false)
        }
        val deadline = SystemClock.elapsedRealtime() + HIDE_KEYBOARD_TIMEOUT_MS
        while (isImeVisible()) {
            val remaining = deadline - SystemClock.elapsedRealtime()
            if (remaining <= 0L) break
            withTimeoutOrNull(minOf(remaining, HIDE_KEYBOARD_POLL_MS)) {
                eventFlow.first()
            }
        }
        return UiOpResult(ok = true, wasVisible = true, dismissed = !isImeVisible())
    }

    suspend fun scrollNode(index: Int?, direction: String): Boolean {
        val dir = direction.trim().lowercase(Locale.ROOT)
        if (dir !in setOf("up", "down", "left", "right")) return false

        val semanticActionId = when (dir) {
            "down" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_DOWN.id
            "up" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_UP.id
            "right" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_RIGHT.id
            "left" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_LEFT.id
            else -> return false
        }
        val fallbackActionId = when (dir) {
            "down", "right" -> AccessibilityNodeInfo.ACTION_SCROLL_FORWARD
            else -> AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD
        }

        val target = if (index != null) {
            activeNodes[index]
        } else {
            rootInActiveWindow?.let(::findFirstScrollableNode)
        }

        var current = target
        var depth = 0
        while (current != null && depth < MAX_PARENT_CLIMB) {
            if (current.isScrollable) {
                val hasDirectional = current.actionList.any { it.id == semanticActionId }
                if (hasDirectional && current.performAction(semanticActionId)) {
                    return true
                }
                if (current.performAction(fallbackActionId)) {
                    return true
                }
            }
            current = current.parent
            depth++
        }

        val bounds = Rect()
        if (target != null) {
            target.getBoundsInScreen(bounds)
        }
        if (bounds.isEmpty) {
            val (screenWidth, screenHeight) = readScreenDimensions()
            bounds.set(0, 0, screenWidth, screenHeight)
        }
        if (bounds.isEmpty) return false

        val insetX = bounds.width() * 0.2f
        val insetY = bounds.height() * 0.2f
        val centerX = bounds.exactCenterX()
        val centerY = bounds.exactCenterY()

        val (startX, startY, endX, endY) = when (dir) {
            // Swipe finger up to scroll content down.
            "down" -> floatArrayOf(centerX, bounds.bottom - insetY, centerX, bounds.top + insetY)
            // Swipe finger down to scroll content up.
            "up" -> floatArrayOf(centerX, bounds.top + insetY, centerX, bounds.bottom - insetY)
            // Swipe finger left to scroll content right.
            "right" -> floatArrayOf(bounds.right - insetX, centerY, bounds.left + insetX, centerY)
            // Swipe finger right to scroll content left.
            "left" -> floatArrayOf(bounds.left + insetX, centerY, bounds.right - insetX, centerY)
            else -> return false
        }
        return swipe(startX, startY, endX, endY, durationMs = 300L)
    }

    suspend fun tapCoordinates(x: Float, y: Float, durationMs: Long = 50L): Boolean {
        if (!x.isFinite() || !y.isFinite() || x < 0f || y < 0f) return false
        val safeDuration = durationMs.coerceIn(1L, 5_000L)
        val path = Path().apply { moveTo(x, y) }
        val stroke = GestureDescription.StrokeDescription(path, 0L, safeDuration)
        val gesture = GestureDescription.Builder().addStroke(stroke).build()
        return dispatchGestureAwait(gesture, safeDuration + 2_000L)
    }

    suspend fun swipe(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        durationMs: Long = 300L,
    ): Boolean {
        if (!startX.isFinite() || !startY.isFinite() || !endX.isFinite() || !endY.isFinite()) {
            return false
        }
        if (startX < 0f || startY < 0f || endX < 0f || endY < 0f) {
            return false
        }
        val safeDuration = durationMs.coerceIn(1L, 5_000L)
        val path = Path().apply {
            moveTo(startX, startY)
            lineTo(endX, endY)
        }
        val stroke = GestureDescription.StrokeDescription(path, 0L, safeDuration)
        val gesture = GestureDescription.Builder().addStroke(stroke).build()
        return dispatchGestureAwait(gesture, safeDuration + 2_000L)
    }

    fun performGlobalActionByName(name: String): Boolean {
        return when (name.trim().lowercase(Locale.ROOT)) {
            "back" -> performGlobalAction(GLOBAL_ACTION_BACK)
            "home" -> performGlobalAction(GLOBAL_ACTION_HOME)
            "recents" -> performGlobalAction(GLOBAL_ACTION_RECENTS)
            "notifications" -> performGlobalAction(GLOBAL_ACTION_NOTIFICATIONS)
            "quick_settings" -> performGlobalAction(GLOBAL_ACTION_QUICK_SETTINGS)
            "lock_screen" -> performGlobalAction(GLOBAL_ACTION_LOCK_SCREEN)
            "dismiss_notification_shade" -> performGlobalAction(GLOBAL_ACTION_DISMISS_NOTIFICATION_SHADE)
            "media_play_pause" -> dispatchMediaPlayPause()
            else -> false
        }
    }

    suspend fun takeScreenshotBase64(
        maxWidth: Int = 1080,
        quality: Int = 75,
    ): Result<ScreenshotCapture> {
        val packageAtCapture = _currentPackageName.value
        val (screenWidth, screenHeight) = readScreenDimensions()
        val captureResult = withoutControlOverlay {
            withTimeoutOrNull(SCREENSHOT_TIMEOUT_MS) { captureDisplay() }
        } ?: return Result.failure(IllegalStateException("takeScreenshot timed out"))

        val screenshot = captureResult.getOrElse { return Result.failure(it) }
        val safeMaxWidth = maxWidth.coerceAtLeast(1)
        val safeQuality = quality.coerceIn(1, 100)

        return withContext(Dispatchers.Default) {
            runCatching {
                val hardwareBuffer = screenshot.hardwareBuffer
                val hwBitmap = try {
                    Bitmap.wrapHardwareBuffer(hardwareBuffer, screenshot.colorSpace)
                        ?: throw IllegalStateException("Failed to wrap screenshot HardwareBuffer")
                } finally {
                    hardwareBuffer.close()
                }

                val swBitmap = try {
                    hwBitmap.copy(Bitmap.Config.ARGB_8888, false)
                        ?: throw IllegalStateException("Failed to copy screenshot to software bitmap")
                } finally {
                    hwBitmap.recycle()
                }

                val scaledBitmap = if (swBitmap.width > safeMaxWidth) {
                    val ratio = safeMaxWidth.toFloat() / swBitmap.width.toFloat()
                    val targetHeight = (swBitmap.height * ratio).roundToInt().coerceAtLeast(1)
                    Bitmap.createScaledBitmap(swBitmap, safeMaxWidth, targetHeight, true)
                } else {
                    swBitmap
                }

                try {
                    val output = ByteArrayOutputStream()
                    if (!scaledBitmap.compress(Bitmap.CompressFormat.JPEG, safeQuality, output)) {
                        throw IllegalStateException("Failed to compress screenshot to JPEG")
                    }
                    ScreenshotCapture(
                        mimeType = "image/jpeg",
                        dataBase64 = Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP),
                        width = scaledBitmap.width,
                        height = scaledBitmap.height,
                        screenWidth = screenWidth,
                        screenHeight = screenHeight,
                        packageName = packageAtCapture,
                    )
                } finally {
                    if (scaledBitmap !== swBitmap) {
                        scaledBitmap.recycle()
                    }
                    swBitmap.recycle()
                }
            }
        }
    }

    private suspend fun captureDisplay(): Result<ScreenshotResult> =
        suspendCancellableCoroutine<Result<ScreenshotResult>> { continuation ->
            try {
                takeScreenshot(
                    Display.DEFAULT_DISPLAY,
                    mainExecutor,
                    object : TakeScreenshotCallback {
                        override fun onSuccess(screenshot: ScreenshotResult) {
                            if (continuation.isActive) {
                                continuation.resume(Result.success(screenshot))
                            } else {
                                screenshot.hardwareBuffer.close()
                            }
                        }

                        override fun onFailure(errorCode: Int) {
                            if (continuation.isActive) {
                                continuation.resume(
                                    Result.failure(
                                        IllegalStateException("takeScreenshot failed with error code $errorCode"),
                                    ),
                                )
                            }
                        }
                    },
                )
            } catch (e: RuntimeException) {
                if (continuation.isActive) {
                    continuation.resume(Result.failure(e))
                }
            }
        }

    private suspend fun <T> withoutControlOverlay(capture: suspend () -> T): T =
        controlOverlay?.whileHidden(capture) ?: capture()

    suspend fun waitForUi(
        textContains: String? = null,
        textAny: List<String>? = null,
        textAbsent: String? = null,
        packageName: String? = null,
        imeVisible: Boolean? = null,
        timeoutMs: Long = 3_000L,
    ): WaitForUiResult {
        val safeTimeout = timeoutMs.coerceIn(MIN_WAIT_MS, MAX_WAIT_MS)
        val deadline = SystemClock.elapsedRealtime() + safeTimeout

        while (true) {
            val tree = captureScreenTree()
            if (
                matchesWaitCriteria(
                    tree = tree,
                    textContains = textContains,
                    textAny = textAny,
                    textAbsent = textAbsent,
                    packageName = packageName,
                    imeVisible = imeVisible,
                )
            ) {
                return WaitForUiResult(tree = tree, matched = true)
            }
            val remaining = deadline - SystemClock.elapsedRealtime()
            if (remaining <= 0L) {
                return WaitForUiResult(tree = tree, matched = false)
            }
            withTimeoutOrNull(minOf(remaining, EVENT_POLL_INTERVAL_MS)) {
                eventFlow.first()
            }
        }
    }

    fun toJson(tree: ScreenTreeResult): JsonObject = buildJsonObject {
        put("package_name", tree.packageName)
        put("screen_width", tree.screenWidth)
        put("screen_height", tree.screenHeight)
        put("ime_visible", tree.imeVisible)
        put("truncated", tree.truncated)
        put(
            "nodes",
            buildJsonArray {
                for (node in tree.nodes) {
                    add(
                        buildJsonObject {
                            put("index", node.index)
                            node.viewId?.let { put("view_id", it) }
                            node.className?.let { put("class_name", it) }
                            node.text?.let { put("text", it) }
                            node.contentDesc?.let { put("content_desc", it) }
                            node.hintText?.let { put("hint_text", it) }
                            putJsonObject("bounds") {
                                put("left", node.left)
                                put("top", node.top)
                                put("right", node.right)
                                put("bottom", node.bottom)
                            }
                            if (node.clickable) put("clickable", true)
                            if (node.longClickable) put("long_clickable", true)
                            if (node.editable) put("editable", true)
                            if (node.scrollable) put("scrollable", true)
                            if (node.checkable) put("checkable", true)
                            node.checked?.let { put("checked", it) }
                            if (node.focused) put("focused", true)
                            if (!node.enabled) put("enabled", false)
                        },
                    )
                }
            },
        )
    }

    private fun readScreenDimensions(): Pair<Int, Int> {
        val windowManager = getSystemService(WindowManager::class.java)
        val bounds = windowManager?.currentWindowMetrics?.bounds
        return if (bounds != null) {
            bounds.width() to bounds.height()
        } else {
            0 to 0
        }
    }

    private fun findFirstScrollableNode(root: AccessibilityNodeInfo): AccessibilityNodeInfo? {
        val queue = ArrayDeque<AccessibilityNodeInfo>()
        queue.add(root)
        while (queue.isNotEmpty()) {
            val current = queue.removeFirst()
            if (current.isVisibleToUser && current.isScrollable) {
                return current
            }
            for (i in 0 until current.childCount) {
                val child = current.getChild(i) ?: continue
                queue.add(child)
            }
        }
        return null
    }

    private suspend fun dispatchGestureAwait(
        gesture: GestureDescription,
        timeoutMs: Long,
    ): Boolean {
        val overlay = controlOverlay ?: return dispatchGestureNow(gesture, timeoutMs)
        val area = RectF()
        val stroke = RectF()
        for (index in 0 until gesture.strokeCount) {
            gesture.getStroke(index).path.computeBounds(stroke, true)
            if (index == 0) area.set(stroke) else area.union(stroke)
        }
        return overlay.lettingThrough(area) { dispatchGestureNow(gesture, timeoutMs) }
    }

    private suspend fun dispatchGestureNow(
        gesture: GestureDescription,
        timeoutMs: Long,
    ): Boolean = withTimeoutOrNull(timeoutMs) {
        suspendCancellableCoroutine { continuation ->
            val dispatched = dispatchGesture(
                gesture,
                object : GestureResultCallback() {
                    override fun onCompleted(gestureDescription: GestureDescription?) {
                        if (continuation.isActive) {
                            continuation.resume(true)
                        }
                    }

                    override fun onCancelled(gestureDescription: GestureDescription?) {
                        if (continuation.isActive) {
                            continuation.resume(false)
                        }
                    }
                },
                null,
            )
            if (!dispatched && continuation.isActive) {
                continuation.resume(false)
            }
        }
    } ?: false

    private fun dispatchMediaPlayPause(): Boolean {
        val audioManager = getSystemService(AudioManager::class.java) ?: return false
        audioManager.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE))
        audioManager.dispatchMediaKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE))
        return true
    }
}
