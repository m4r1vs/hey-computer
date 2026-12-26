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
import io.github.m4r1vs.heycomputer.wire.GestureStroke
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

data class ScrollCollectResult(
    val packageName: String?,
    val items: List<List<String>>,
    val swipes: Int,
    val gapSwipes: Int = 0,
    val reachedEnd: Boolean,
    val stoppedReason: String,
    val finalTree: ScreenTreeResult? = null,
)

internal data class TreeCandidate(
    val snapshot: UiNodeSnapshot,
    val parentIdx: Int?,
    val rawNode: AccessibilityNodeInfo? = null,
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
        private const val MAX_COLLECTED_ITEMS = 1_000
        private const val COLLECT_RECENT_WINDOW = 60
        private const val SCROLL_COLLECT_MAX_SWIPES = 100
        private const val SCROLL_COLLECT_SWIPE_DURATION_MS = 240L
        private const val SCROLL_COLLECT_BRAKE_HOLD_MS = 120L
        private const val SCROLL_COLLECT_MAX_DURATION_MS = 105_000L
        private const val SCROLL_COLLECT_MAX_BACKTRACKS = 6
        private const val SCROLL_COLLECT_WIGGLE_DURATION_MS = 180L
        private const val SCROLL_COLLECT_STALL_WAIT_MS = 800L
        private const val SCROLL_COLLECT_WIGGLE_SETTLE_MS = 900L
        private const val MULTI_TAP_GAP_MS = 75L

        /**
         * Conservative lossless pruning for dense Android lists (when
         * `includeNonInteractive == false`):
         * 1. Collapse unlabeled exact-bounds wrapper containers, preserving the
         *    richer `viewId` and merging `clickable`/`longClickable`/`focused`.
         * 2. Drop non-interactive child nodes whose label (`contentDesc` or
         *    `text`) exactly duplicates their nearest kept ancestor's label.
         */
        internal fun pruneCandidates(
            candidates: List<TreeCandidate>,
            limit: Int,
        ): Pair<List<TreeCandidate>, Boolean> {
            val kept = mutableListOf<TreeCandidate>()
            val oldToKept = HashMap<Int, Int>(candidates.size)
            var truncated = false

            for ((origIdx, cand) in candidates.withIndex()) {
                val parentKeptIdx = cand.parentIdx?.let { oldToKept[it] }
                val parent = parentKeptIdx?.let { kept[it] }
                val s = cand.snapshot

                val isUnlabeled = s.text.isNullOrBlank() &&
                    s.contentDesc.isNullOrBlank() &&
                    s.hintText.isNullOrBlank()
                val isSimpleContainer = isUnlabeled && !s.editable && !s.scrollable && !s.checkable

                if (parent != null && isSimpleContainer) {
                    val p = parent.snapshot
                    val parentUnlabeled = p.text.isNullOrBlank() &&
                        p.contentDesc.isNullOrBlank() &&
                        p.hintText.isNullOrBlank()
                    if (
                        parentUnlabeled &&
                        !p.editable &&
                        !p.scrollable &&
                        !p.checkable &&
                        p.left == s.left &&
                        p.top == s.top &&
                        p.right == s.right &&
                        p.bottom == s.bottom
                    ) {
                        val preferChildId = p.viewId.isNullOrBlank() && !s.viewId.isNullOrBlank()
                        val mergedSnapshot = p.copy(
                            viewId = if (preferChildId) s.viewId else p.viewId,
                            className = if (preferChildId) s.className else p.className,
                            clickable = p.clickable || s.clickable,
                            longClickable = p.longClickable || s.longClickable,
                            focused = p.focused || s.focused,
                        )
                        val mergedRaw = if (preferChildId && cand.rawNode != null) cand.rawNode else parent.rawNode
                        kept[parentKeptIdx] = parent.copy(snapshot = mergedSnapshot, rawNode = mergedRaw)
                        oldToKept[origIdx] = parentKeptIdx
                        continue
                    }
                }

                val isNonInteractive = !s.clickable &&
                    !s.longClickable &&
                    !s.editable &&
                    !s.scrollable &&
                    !s.checkable
                if (parent != null && isNonInteractive && s.hintText.isNullOrBlank()) {
                    val p = parent.snapshot
                    val dupDesc = s.text.isNullOrBlank() &&
                        !s.contentDesc.isNullOrBlank() &&
                        s.contentDesc == p.contentDesc
                    val dupText = !s.text.isNullOrBlank() &&
                        s.contentDesc.isNullOrBlank() &&
                        (s.text == p.text || s.text == p.contentDesc)
                    if (dupDesc || dupText) {
                        oldToKept[origIdx] = parentKeptIdx
                        continue
                    }
                }

                if (kept.size >= limit) {
                    truncated = true
                    break
                }
                val newIdx = kept.size
                kept.add(cand.copy(snapshot = s.copy(index = newIdx), parentIdx = parentKeptIdx))
                oldToKept[origIdx] = newIdx
            }

            return kept to truncated
        }

        private fun isOrderedSubsequence(shorter: List<String>, longer: List<String>): Boolean {
            if (shorter.isEmpty() || shorter.size >= longer.size) return false
            var j = 0
            for (el in longer) {
                if (el == shorter[j]) {
                    j++
                    if (j == shorter.size) return true
                }
            }
            return false
        }

        /**
         * Returns true when [partial] is a strictly less complete version of
         * [full], supporting both positional `view_ids` rows with `""`
         * placeholders (e.g. top-clipped `["", "Jonna", "Following"]` vs
         * `["jonna_handle", "Jonna", "Following"]`, or bottom-clipped
         * `["alice", "", "Following"]` vs `["alice", "Alice", "Following"]`)
         * and compact non-`view_ids` rows (`["alice"]`, `["Alice", "Following"]`).
         */
        internal fun isPartialRowOf(partial: List<String>, full: List<String>): Boolean {
            val partialNonEmpty = partial.count { it.isNotEmpty() }
            val fullNonEmpty = full.count { it.isNotEmpty() }
            if (partialNonEmpty == 0 || partialNonEmpty >= fullNonEmpty) return false

            if (partial.size <= full.size && (partial.any { it.isEmpty() } || full.any { it.isEmpty() })) {
                val positionalMatch = partial.indices.all { idx ->
                    partial[idx].isEmpty() || partial[idx] == full[idx]
                }
                if (positionalMatch) return true
            }

            val pClean = partial.filter { it.isNotEmpty() }
            val fClean = full.filter { it.isNotEmpty() }
            return isOrderedSubsequence(pClean, fClean)
        }

        internal fun screensOverlap(
            prevRows: List<List<String>>,
            currRows: List<List<String>>,
        ): Boolean {
            val normPrev = prevRows
                .map { raw -> raw.map { it.trim() }.dropLastWhile { it.isEmpty() } }
                .filter { it.any(String::isNotEmpty) }
            val normCurr = currRows
                .map { raw -> raw.map { it.trim() }.dropLastWhile { it.isEmpty() } }
                .filter { it.any(String::isNotEmpty) }
            if (normPrev.isEmpty() || normCurr.isEmpty()) return false
            return normCurr.any { cur ->
                normPrev.any { prev ->
                    cur == prev || isPartialRowOf(cur, prev) || isPartialRowOf(prev, cur)
                }
            }
        }

        /**
         * Merge a newly scraped screen's rows into [collected] in encounter
         * order with exact dedup + partial-edge-row positional/subsequence
         * upgrade and clipped-fragment suppression:
         * - Exact duplicate -> skip
         * - New row extends a recent clipped row with the same non-empty
         *   leading cell (e.g. `["alice"]` or `["alice","","Following"]` ->
         *   `["alice","Alice","Following"]`) -> upgrade in place and count as progress
         * - New row is a clipped fragment of an already-collected recent row
         *   (e.g. top-clipped `["","Jonna","Following"]`, `["Alice","Following"]`,
         *   or `["","","Following"]`) -> skip
         * Returns the number of newly added or upgraded rows.
         */
        internal fun mergeCollectedRows(
            collected: MutableList<List<String>>,
            seen: MutableSet<List<String>>,
            screenRows: List<List<String>>,
            maxItems: Int = MAX_COLLECTED_ITEMS,
        ): Int {
            var addedOrUpgraded = 0
            for (raw in screenRows) {
                val row = raw.map { it.trim() }.dropLastWhile { it.isEmpty() }
                if (row.isEmpty() || row.all { it.isEmpty() }) continue
                if (row in seen) continue

                val windowStart = maxOf(0, collected.size - COLLECT_RECENT_WINDOW)
                var handled = false
                for (i in collected.lastIndex downTo windowStart) {
                    val existing = collected[i]
                    val samePrimaryKey = existing.firstOrNull()?.isNotEmpty() == true &&
                        existing.firstOrNull() == row.firstOrNull()
                    if (samePrimaryKey && isPartialRowOf(existing, row)) {
                        seen.remove(existing)
                        collected[i] = row
                        seen.add(row)
                        addedOrUpgraded++
                        handled = true
                        break
                    }
                    if (isPartialRowOf(row, existing)) {
                        handled = true
                        break
                    }
                }
                if (handled) continue
                if (collected.size >= maxItems) break

                collected.add(row)
                seen.add(row)
                addedOrUpgraded++
            }
            return addedOrUpgraded
        }

        /**
         * Group flat `(top, bottom, left, text)` elements into horizontal row
         * bands for WebView or non-RecyclerView scroll containers.
         */
        internal fun clusterFlatNodesIntoRows(
            entries: List<FlatTextEntry>,
            stopWhenText: String? = null,
        ): Pair<List<List<String>>, Boolean> {
            val sorted = entries.sortedWith(compareBy<FlatTextEntry>({ it.top }, { it.left }))
            val bands = mutableListOf<MutableList<FlatTextEntry>>()
            var bandBottom = Int.MIN_VALUE
            for (entry in sorted) {
                if (bands.isEmpty() || entry.top >= bandBottom) {
                    bands.add(mutableListOf(entry))
                    bandBottom = entry.bottom
                } else {
                    bands.last().add(entry)
                    if (entry.bottom > bandBottom) bandBottom = entry.bottom
                }
            }
            val needle = stopWhenText?.trim()?.takeIf { it.isNotEmpty() }
            val rows = mutableListOf<List<String>>()
            for (band in bands) {
                val ordered = band.sortedWith(compareBy<FlatTextEntry>({ it.left }, { it.top }))
                if (needle != null && ordered.any { it.text.contains(needle, ignoreCase = true) }) {
                    return rows to true
                }
                val cols = linkedSetOf<String>()
                for (item in ordered) {
                    val t = item.text.trim()
                    if (t.isNotEmpty()) cols.add(t)
                }
                if (cols.isNotEmpty()) rows.add(cols.toList())
            }
            return rows to false
        }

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
        val candidates = mutableListOf<TreeCandidate>()
        val candidateCap = if (includeNonInteractive) limit else minOf(limit * 2 + 40, MAX_TREE_NODES * 2)
        val rect = Rect()
        var traversalTruncated = false

        fun traverse(node: AccessibilityNodeInfo, parentCandIdx: Int?) {
            if (candidates.size >= candidateCap) {
                traversalTruncated = true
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

            var nextParentIdx = parentCandIdx
            if (keep) {
                node.getBoundsInScreen(rect)
                if (includeNonInteractive || !rect.isEmpty) {
                    val idx = candidates.size
                    @Suppress("DEPRECATION")
                    val checkedState = if (node.isCheckable) node.isChecked else null
                    candidates.add(
                        TreeCandidate(
                            snapshot = UiNodeSnapshot(
                                index = idx,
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
                            parentIdx = parentCandIdx,
                            rawNode = node,
                        ),
                    )
                    nextParentIdx = idx
                }
            }

            val childCount = node.childCount
            for (i in 0 until childCount) {
                if (candidates.size >= candidateCap) {
                    traversalTruncated = true
                    return
                }
                val child = node.getChild(i) ?: continue
                traverse(child, nextParentIdx)
            }
        }

        traverse(root, null)

        val (finalCandidates, pruneTruncated) = if (includeNonInteractive) {
            candidates.take(limit) to (traversalTruncated || candidates.size > limit)
        } else {
            pruneCandidates(candidates, limit)
        }
        val results = finalCandidates.mapIndexed { idx, cand ->
            cand.rawNode?.let { activeNodes[idx] = it }
            cand.snapshot.copy(index = idx)
        }

        ScreenTreeResult(
            packageName = pkg,
            screenWidth = screenWidth,
            screenHeight = screenHeight,
            nodes = results,
            truncated = traversalTruncated || pruneTruncated,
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
    suspend fun tapNodeDetailed(index: Int, longClick: Boolean = false, count: Int = 1): UiOpResult {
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
            count = count,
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

    suspend fun tapCoordinates(x: Float, y: Float, durationMs: Long = 50L, count: Int = 1): Boolean {
        if (!x.isFinite() || !y.isFinite() || x < 0f || y < 0f) return false
        val safeCount = count.coerceIn(1, 3)
        if (safeCount == 1) {
            val safeDuration = durationMs.coerceIn(1L, 5_000L)
            val path = Path().apply { moveTo(x, y) }
            val stroke = GestureDescription.StrokeDescription(path, 0L, safeDuration)
            val gesture = GestureDescription.Builder().addStroke(stroke).build()
            return dispatchGestureAwait(gesture, safeDuration + 2_000L)
        }
        // Dispatch multi-tap inside one atomic GestureDescription so consecutive presses stay
        // reliably within Android's ~300 ms double-tap window.
        val safePress = durationMs.coerceIn(1L, 150L)
        val builder = GestureDescription.Builder()
        for (i in 0 until safeCount) {
            val start = i * (safePress + MULTI_TAP_GAP_MS)
            val path = Path().apply { moveTo(x, y) }
            builder.addStroke(GestureDescription.StrokeDescription(path, start, safePress))
        }
        val totalMs = safeCount * safePress + (safeCount - 1) * MULTI_TAP_GAP_MS
        return dispatchGestureAwait(builder.build(), totalMs + 2_000L)
    }

    private fun buildAndroidPath(points: List<PathPt>, smooth: Boolean): Path {
        val clean = GesturePathMath.dedupeAdjacent(points)
        val path = Path()
        if (clean.isEmpty()) return path
        path.moveTo(clean[0].x, clean[0].y)
        if (!smooth || clean.size <= 2) {
            for (i in 1 until clean.size) {
                path.lineTo(clean[i].x, clean[i].y)
            }
        } else {
            for (seg in GesturePathMath.buildCatmullRomCubics(clean)) {
                path.cubicTo(seg.c1.x, seg.c1.y, seg.c2.x, seg.c2.y, seg.end.x, seg.end.y)
            }
        }
        return path
    }

    /**
     * Dispatches one or more continuous multi-point paths (straight polylines or smooth
     * Catmull-Rom cubic Bézier curves) with optional start/end stationary holds for drag-and-drop
     * or simultaneous multi-finger execution.
     */
    suspend fun dispatchGesturePath(
        strokes: List<GestureStroke>,
        pauseMs: Long = 60L,
        simultaneous: Boolean = false,
        isStopped: () -> Boolean = { false },
        onStroke: (
            primary: List<ScreenPoint>,
            secondary: List<ScreenPoint>?,
            holdStartMs: Int,
            durationMs: Int,
            holdEndMs: Int,
            isFirst: Boolean,
        ) -> Unit = { _, _, _, _, _, _ -> },
    ): UiOpResult {
        if (strokes.isEmpty()) return UiOpResult(ok = false, error = "gesture_path requires at least 1 stroke")
        if (simultaneous) {
            if (strokes.size !in 2..5) {
                return UiOpResult(ok = false, error = "simultaneous gesture_path requires 2..5 strokes")
            }
            val builder = GestureDescription.Builder()
            val unionBounds = RectF()
            var hasBounds = false
            var maxDuration = 0L
            val sampledList = ArrayList<List<ScreenPoint>>(strokes.size)
            for ((idx, stroke) in strokes.withIndex()) {
                val raw = stroke.points.map { PathPt(it.x.toFloat(), it.y.toFloat()) }
                if (raw.size < 2 || raw.any { !it.x.isFinite() || !it.y.isFinite() || it.x < 0f || it.y < 0f }) {
                    return UiOpResult(ok = false, error = "stroke $idx has invalid coordinates")
                }
                val smooth = stroke.smooth == true
                val dur = (stroke.durationMs ?: 300).toLong().coerceIn(20L, 5_000L)
                val path = buildAndroidPath(raw, smooth)
                val bounds = RectF()
                path.computeBounds(bounds, true)
                if (!hasBounds) {
                    unionBounds.set(bounds)
                    hasBounds = true
                } else {
                    unionBounds.union(bounds)
                }
                builder.addStroke(GestureDescription.StrokeDescription(path, 0L, dur))
                maxDuration = maxOf(maxDuration, dur)
                sampledList += GesturePathMath.sampleStrokePolyline(raw, smooth).map { ScreenPoint(it.x, it.y) }
            }
            if (isStopped()) return UiOpResult(ok = false, error = "stopped")
            onStroke(sampledList[0], sampledList.getOrNull(1), 0, maxDuration.toInt(), 0, true)
            val gesture = builder.build()
            val overlay = controlOverlay
            val ok = if (overlay != null) {
                overlay.lettingThrough(unionBounds) { dispatchGestureNow(gesture, maxDuration + 2_000L) }
            } else {
                dispatchGestureNow(gesture, maxDuration + 2_000L)
            }
            return if (ok) UiOpResult(ok = true) else UiOpResult(ok = false, error = "Failed to dispatch simultaneous gesture_path")
        }

        val safePause = pauseMs.coerceIn(0L, 2_000L)
        for ((idx, stroke) in strokes.withIndex()) {
            if (isStopped()) return UiOpResult(ok = false, error = "stopped")
            val raw = stroke.points.map { PathPt(it.x.toFloat(), it.y.toFloat()) }
            if (raw.size < 2 || raw.any { !it.x.isFinite() || !it.y.isFinite() || it.x < 0f || it.y < 0f }) {
                return UiOpResult(ok = false, error = "stroke $idx has invalid coordinates")
            }
            val smooth = stroke.smooth == true
            val holdStart = (stroke.holdStartMs ?: 0).toLong().coerceIn(0L, 3_000L)
            val duration = (stroke.durationMs ?: 300).toLong().coerceIn(20L, 5_000L)
            val holdEnd = (stroke.holdEndMs ?: 0).toLong().coerceIn(0L, 2_000L)
            val clean = GesturePathMath.dedupeAdjacent(raw)
            val sampled = GesturePathMath.sampleStrokePolyline(raw, smooth).map { ScreenPoint(it.x, it.y) }

            onStroke(sampled, null, holdStart.toInt(), duration.toInt(), holdEnd.toInt(), idx == 0)

            val ok = dispatchSinglePathStroke(clean, smooth, holdStart, duration, holdEnd)
            if (!ok) {
                return UiOpResult(ok = false, error = "Failed to dispatch gesture_path stroke $idx")
            }
            if (idx < strokes.lastIndex && safePause > 0L) {
                delay(safePause)
            }
        }
        return UiOpResult(ok = true)
    }

    private suspend fun dispatchSinglePathStroke(
        clean: List<PathPt>,
        smooth: Boolean,
        holdStartMs: Long,
        durationMs: Long,
        holdEndMs: Long,
    ): Boolean {
        if (clean.isEmpty()) return false
        if (clean.size == 1) {
            return tapCoordinates(clean[0].x, clean[0].y, (holdStartMs + durationMs + holdEndMs).coerceIn(1L, 5_000L))
        }
        val movePath = buildAndroidPath(clean, smooth)
        val bounds = RectF()
        movePath.computeBounds(bounds, true)

        // Android parameterizes StrokeDescription.path by arc length, so zero-length stationary
        // holds require separate continued strokes (willContinue = true -> continueStroke).
        val phases = ArrayList<Pair<GestureDescription, Long>>(3)
        var activeStroke: GestureDescription.StrokeDescription? = null
        if (holdStartMs > 0L) {
            val startPath = Path().apply { moveTo(clean.first().x, clean.first().y) }
            val startStroke = GestureDescription.StrokeDescription(startPath, 0L, holdStartMs, true)
            phases += GestureDescription.Builder().addStroke(startStroke).build() to holdStartMs
            activeStroke = startStroke
        }
        val moveStroke = if (activeStroke != null) {
            activeStroke.continueStroke(movePath, 0L, durationMs, holdEndMs > 0L)
        } else {
            GestureDescription.StrokeDescription(movePath, 0L, durationMs, holdEndMs > 0L)
        }
        phases += GestureDescription.Builder().addStroke(moveStroke).build() to durationMs
        if (holdEndMs > 0L) {
            val endPath = Path().apply { moveTo(clean.last().x, clean.last().y) }
            val endStroke = moveStroke.continueStroke(endPath, 0L, holdEndMs, false)
            phases += GestureDescription.Builder().addStroke(endStroke).build() to holdEndMs
        }

        suspend fun runPhases(): Boolean {
            for ((gesture, dur) in phases) {
                if (!dispatchGestureNow(gesture, dur + 2_000L)) return false
            }
            return true
        }
        val overlay = controlOverlay ?: return runPhases()
        return overlay.lettingThrough(bounds) { runPhases() }
    }

    /**
     * Dispatches a synchronized two-finger pinch/spread (and optional twist rotation) centered at
     * ([cx], [cy]).
     */
    suspend fun pinch(
        cx: Float,
        cy: Float,
        startDistance: Float,
        endDistance: Float,
        angleDeg: Float = 45f,
        rotationDeg: Float = 0f,
        durationMs: Long = 350L,
    ): Boolean {
        if (!cx.isFinite() || !cy.isFinite() || cx < 0f || cy < 0f) return false
        val safeDur = durationMs.coerceIn(50L, 5_000L)
        val (fingerA, fingerB) = GesturePathMath.pinchPaths(
            cx = cx,
            cy = cy,
            startDistance = startDistance.coerceIn(20f, 2_000f),
            endDistance = endDistance.coerceIn(20f, 2_000f),
            angleDeg = angleDeg,
            rotationDeg = rotationDeg,
        )
        val smooth = rotationDeg != 0f
        val pathA = buildAndroidPath(fingerA, smooth)
        val pathB = buildAndroidPath(fingerB, smooth)
        val gesture = GestureDescription.Builder()
            .addStroke(GestureDescription.StrokeDescription(pathA, 0L, safeDur))
            .addStroke(GestureDescription.StrokeDescription(pathB, 0L, safeDur))
            .build()
        return dispatchGestureAwait(gesture, safeDur + 2_000L)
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

    /**
     * Drag from `(startX, startY)` to `(endX, endY)` over [durationMs] and hold
     * stationary at the endpoint for [holdMs] before lifting (`ACTION_UP`).
     * The brief end-of-stroke dwell drains Android's `VelocityTracker` so
     * `OverScroller` does not trigger kinetic fling overshoot past the viewport.
     */
    suspend fun swipeControlled(
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        durationMs: Long = SCROLL_COLLECT_SWIPE_DURATION_MS,
        holdMs: Long = SCROLL_COLLECT_BRAKE_HOLD_MS,
    ): Boolean {
        if (!startX.isFinite() || !startY.isFinite() || !endX.isFinite() || !endY.isFinite()) {
            return false
        }
        if (startX < 0f || startY < 0f || endX < 0f || endY < 0f) {
            return false
        }
        val safeDrag = durationMs.coerceIn(50L, 5_000L)
        val safeHold = holdMs.coerceIn(0L, 500L)
        if (safeHold == 0L) {
            return swipe(startX, startY, endX, endY, safeDrag)
        }
        val dragPath = Path().apply {
            moveTo(startX, startY)
            lineTo(endX, endY)
        }
        val dragStroke = GestureDescription.StrokeDescription(dragPath, 0L, safeDrag, true)
        val holdPath = Path().apply { moveTo(endX, endY) }
        val holdStroke = dragStroke.continueStroke(holdPath, 0L, safeHold, false)
        val dragGesture = GestureDescription.Builder().addStroke(dragStroke).build()
        val holdGesture = GestureDescription.Builder().addStroke(holdStroke).build()

        val area = RectF(
            minOf(startX, endX),
            minOf(startY, endY),
            maxOf(startX, endX),
            maxOf(startY, endY),
        )
        suspend fun runBoth(): Boolean {
            if (!dispatchGestureNow(dragGesture, safeDrag + 2_000L)) {
                return false
            }
            return dispatchGestureNow(holdGesture, safeHold + 2_000L)
        }
        val overlay = controlOverlay ?: return runBoth()
        return overlay.lettingThrough(area) { runBoth() }
    }

    suspend fun scrollCollect(
        index: Int? = null,
        direction: String = "down",
        maxSwipes: Int = 25,
        swipePercent: Int = 65,
        settleMs: Long = 200L,
        stopOnUnchanged: Int = 2,
        stopWhenText: String? = null,
        viewIds: List<String>? = null,
        returnTree: Boolean = false,
        isStopped: () -> Boolean = { false },
        onSwipe: (start: ScreenPoint, end: ScreenPoint, durationMs: Int) -> Unit = { _, _, _ -> },
    ): ScrollCollectResult {
        val dir = direction.trim().lowercase(Locale.ROOT).takeIf {
            it in setOf("down", "up", "left", "right")
        } ?: "down"
        val safeMaxSwipes = maxSwipes.coerceIn(1, SCROLL_COLLECT_MAX_SWIPES)
        val safeFraction = swipePercent.coerceIn(25, 85) / 100f
        val safeSettleMs = settleMs.coerceIn(100L, 3_000L)
        val safeStopUnchanged = stopOnUnchanged.coerceIn(1, 5)
        val cleanMarker = stopWhenText?.trim()?.takeIf { it.isNotEmpty() }
        val cleanViewIds = viewIds
            ?.mapNotNull { it.trim().takeIf(String::isNotEmpty) }
            ?.takeIf { it.isNotEmpty() }

        val startedAtMs = SystemClock.elapsedRealtime()
        val collected = mutableListOf<List<String>>()
        val seen = HashSet<List<String>>()
        var swipesDone = 0
        var gapSwipes = 0
        var backtracksDone = 0
        var unchangedStreak = 0
        var hitStopMarker = false
        var pkg: String? = _currentPackageName.value

        fun captureSnapshotAndBounds(): Triple<List<List<String>>, Boolean, Rect> = synchronized(treeLock) {
            val (screenW, screenH) = readScreenDimensions()
            val root = resolveTargetRoot()
            pkg = root?.packageName?.toString() ?: pkg
            val container = resolveScrollCollectContainer(root, index, dir, screenW, screenH)
            val bounds = Rect()
            if (container != null) {
                container.getBoundsInScreen(bounds)
            }
            if (bounds.isEmpty) {
                bounds.set(0, (screenH * 0.1f).roundToInt(), screenW, (screenH * 0.9f).roundToInt())
            }
            val (rows, stoppedByMarker) = if (container != null) {
                extractRowsFromContainer(container, bounds, cleanViewIds, cleanMarker)
            } else {
                emptyList<List<String>>() to false
            }
            Triple(rows, stoppedByMarker, bounds)
        }

        suspend fun performDirectionalSwipe(
            bounds: Rect,
            fraction: Float,
            swipeDir: String,
            durationMs: Long,
            brakeHoldMs: Long = SCROLL_COLLECT_BRAKE_HOLD_MS,
        ): Boolean {
            val insetX = (bounds.width() * 0.12f).coerceAtLeast(24f)
            val insetY = (bounds.height() * 0.12f).coerceAtLeast(24f)
            val cx = bounds.exactCenterX()
            val cy = bounds.exactCenterY()
            val availH = (bounds.height() - insetY * 2f).coerceAtLeast(60f)
            val availW = (bounds.width() - insetX * 2f).coerceAtLeast(60f)
            val spanY = availH * fraction
            val spanX = availW * fraction
            val (sx, sy, ex, ey) = when (swipeDir) {
                "down" -> {
                    val startY = bounds.bottom - insetY
                    floatArrayOf(cx, startY, cx, (startY - spanY).coerceAtLeast(bounds.top + insetY))
                }
                "up" -> {
                    val startY = bounds.top + insetY
                    floatArrayOf(cx, startY, cx, (startY + spanY).coerceAtMost(bounds.bottom - insetY))
                }
                "right" -> {
                    val startX = bounds.right - insetX
                    floatArrayOf(startX, cy, (startX - spanX).coerceAtLeast(bounds.left + insetX), cy)
                }
                "left" -> {
                    val startX = bounds.left + insetX
                    floatArrayOf(startX, cy, (startX + spanX).coerceAtMost(bounds.right - insetX), cy)
                }
                else -> return false
            }
            onSwipe(ScreenPoint(sx, sy), ScreenPoint(ex, ey), durationMs.toInt())
            return swipeControlled(sx, sy, ex, ey, durationMs = durationMs, holdMs = brakeHoldMs)
        }

        val oppositeDir = when (dir) {
            "down" -> "up"
            "up" -> "down"
            "right" -> "left"
            else -> "right"
        }

        // Collect initial screen before swiping.
        var (initialRows, initialMarker, bounds) = withContext(Dispatchers.Main.immediate) {
            captureSnapshotAndBounds()
        }
        mergeCollectedRows(collected, seen, initialRows, MAX_COLLECTED_ITEMS)
        if (initialMarker) {
            val finalTree = if (returnTree) withContext(Dispatchers.Main.immediate) { captureScreenTree() } else null
            return ScrollCollectResult(
                packageName = pkg,
                items = collected,
                swipes = 0,
                gapSwipes = 0,
                reachedEnd = true,
                stoppedReason = "stop_when_text",
                finalTree = finalTree,
            )
        }

        var prevScreenRows = initialRows
        var stoppedReason = "max_swipes"
        var reachedEnd = false

        while (swipesDone < safeMaxSwipes && collected.size < MAX_COLLECTED_ITEMS) {
            if (isStopped()) {
                stoppedReason = "stopped"
                break
            }
            if (SystemClock.elapsedRealtime() - startedAtMs >= SCROLL_COLLECT_MAX_DURATION_MS) {
                stoppedReason = "timeout"
                break
            }
            if (!performDirectionalSwipe(bounds, safeFraction, dir, SCROLL_COLLECT_SWIPE_DURATION_MS)) {
                stoppedReason = "swipe_failed"
                break
            }
            swipesDone++
            if (isStopped()) {
                stoppedReason = "stopped"
                break
            }
            delay(safeSettleMs)
            if (isStopped()) {
                stoppedReason = "stopped"
                break
            }

            val (rows, markerHit, nextBounds) = withContext(Dispatchers.Main.immediate) {
                captureSnapshotAndBounds()
            }
            bounds = nextBounds

            var added = 0
            // Detect zero-overlap jump (e.g. a custom scroller that still coasted
            // past a full screen) and step back half a swipe before merging `rows`
            // so any skipped items are recovered in encounter order.
            if (
                !markerHit &&
                prevScreenRows.size >= 3 &&
                rows.size >= 3 &&
                !screensOverlap(prevScreenRows, rows)
            ) {
                if (backtracksDone < SCROLL_COLLECT_MAX_BACKTRACKS && !isStopped()) {
                    backtracksDone++
                    val halfFraction = (safeFraction * 0.45f).coerceAtLeast(0.18f)
                    if (performDirectionalSwipe(bounds, halfFraction, oppositeDir, SCROLL_COLLECT_SWIPE_DURATION_MS)) {
                        delay(safeSettleMs)
                        if (isStopped()) {
                            stoppedReason = "stopped"
                            break
                        }
                        val (midRows, midMarker, midBounds) = withContext(Dispatchers.Main.immediate) {
                            captureSnapshotAndBounds()
                        }
                        bounds = midBounds
                        if (!screensOverlap(prevScreenRows, midRows)) {
                            gapSwipes++
                        }
                        added += mergeCollectedRows(collected, seen, midRows, MAX_COLLECTED_ITEMS)
                        if (midMarker) {
                            hitStopMarker = true
                            reachedEnd = true
                            stoppedReason = "stop_when_text"
                            break
                        }
                        performDirectionalSwipe(bounds, halfFraction, dir, SCROLL_COLLECT_SWIPE_DURATION_MS)
                        delay(safeSettleMs)
                    } else {
                        gapSwipes++
                    }
                } else {
                    gapSwipes++
                }
            }

            added += mergeCollectedRows(collected, seen, rows, MAX_COLLECTED_ITEMS)
            if (rows.isNotEmpty()) {
                prevScreenRows = rows
            }
            if (markerHit) {
                hitStopMarker = true
                reachedEnd = true
                stoppedReason = "stop_when_text"
                break
            }
            if (collected.size >= MAX_COLLECTED_ITEMS) {
                stoppedReason = "max_items"
                break
            }
            if (added > 0) {
                unchangedStreak = 0
                continue
            }

            unchangedStreak++
            if (unchangedStreak == 1 && safeStopUnchanged > 1 && !isStopped()) {
                // Pagination stall recovery: wait briefly for network-backed lists,
                // then do one gentle reverse-and-forward wiggle (unlocks RecyclerView spinners).
                delay(SCROLL_COLLECT_STALL_WAIT_MS)
                if (isStopped()) {
                    stoppedReason = "stopped"
                    break
                }
                val (lateRows, lateMarker, lateBounds) = withContext(Dispatchers.Main.immediate) {
                    captureSnapshotAndBounds()
                }
                bounds = lateBounds
                val lateAdded = mergeCollectedRows(collected, seen, lateRows, MAX_COLLECTED_ITEMS)
                if (lateRows.isNotEmpty()) {
                    prevScreenRows = lateRows
                }
                if (lateMarker) {
                    hitStopMarker = true
                    reachedEnd = true
                    stoppedReason = "stop_when_text"
                    break
                }
                if (lateAdded > 0) {
                    unchangedStreak = 0
                    continue
                }
                performDirectionalSwipe(bounds, 0.18f, oppositeDir, SCROLL_COLLECT_WIGGLE_DURATION_MS, brakeHoldMs = 0L)
                delay(200L)
                if (isStopped()) {
                    stoppedReason = "stopped"
                    break
                }
                performDirectionalSwipe(bounds, safeFraction, dir, SCROLL_COLLECT_SWIPE_DURATION_MS)
                delay(SCROLL_COLLECT_WIGGLE_SETTLE_MS)
                if (isStopped()) {
                    stoppedReason = "stopped"
                    break
                }
                val (wiggleRows, wiggleMarker, wiggleBounds) = withContext(Dispatchers.Main.immediate) {
                    captureSnapshotAndBounds()
                }
                bounds = wiggleBounds
                val wiggleAdded = mergeCollectedRows(collected, seen, wiggleRows, MAX_COLLECTED_ITEMS)
                if (wiggleRows.isNotEmpty()) {
                    prevScreenRows = wiggleRows
                }
                if (wiggleMarker) {
                    hitStopMarker = true
                    reachedEnd = true
                    stoppedReason = "stop_when_text"
                    break
                }
                if (wiggleAdded > 0) {
                    unchangedStreak = 0
                    continue
                }
            }

            if (unchangedStreak >= safeStopUnchanged) {
                reachedEnd = true
                stoppedReason = "end_of_list"
                break
            }
        }

        val finalTree = if (returnTree && stoppedReason != "stopped") {
            withContext(Dispatchers.Main.immediate) { captureScreenTree() }
        } else {
            null
        }
        return ScrollCollectResult(
            packageName = pkg,
            items = collected,
            swipes = swipesDone,
            gapSwipes = gapSwipes,
            reachedEnd = reachedEnd || hitStopMarker,
            stoppedReason = stoppedReason,
            finalTree = finalTree,
        )
    }

    private fun resolveScrollCollectContainer(
        root: AccessibilityNodeInfo?,
        index: Int?,
        direction: String,
        screenW: Int,
        screenH: Int,
    ): AccessibilityNodeInfo? {
        if (index != null) {
            var cur = activeNodes[index]?.also { it.refresh() }
            var depth = 0
            while (cur != null && depth < MAX_PARENT_CLIMB) {
                if (cur.isScrollable) return cur
                cur = cur.parent
                depth++
            }
        }
        if (root == null) return null

        val wantedAction = when (direction) {
            "down" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_DOWN.id
            "up" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_UP.id
            "right" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_RIGHT.id
            "left" -> AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_LEFT.id
            else -> AccessibilityNodeInfo.ACTION_SCROLL_FORWARD
        }
        val minArea = (screenW.toLong() * screenH.toLong()) / 5L
        val rect = Rect()

        var bestDirNode: AccessibilityNodeInfo? = null
        var bestDirDepth = -1
        var bestDirArea = -1L

        var bestAnyNode: AccessibilityNodeInfo? = null
        var bestAnyDepth = -1
        var bestAnyArea = -1L

        val queue = ArrayDeque<Pair<AccessibilityNodeInfo, Int>>()
        queue.add(root to 0)
        while (queue.isNotEmpty()) {
            val (node, depth) = queue.removeFirst()
            if (!node.isVisibleToUser) continue
            if (node.isScrollable) {
                node.getBoundsInScreen(rect)
                val area = rect.width().toLong().coerceAtLeast(0L) * rect.height().toLong().coerceAtLeast(0L)
                if (area >= minArea) {
                    val hasDir = node.actionList.any { it.id == wantedAction }
                    if (hasDir && (depth > bestDirDepth || (depth == bestDirDepth && area > bestDirArea))) {
                        bestDirNode = node
                        bestDirDepth = depth
                        bestDirArea = area
                    }
                    if (depth > bestAnyDepth || (depth == bestAnyDepth && area > bestAnyArea)) {
                        bestAnyNode = node
                        bestAnyDepth = depth
                        bestAnyArea = area
                    }
                }
            }
            for (i in 0 until node.childCount) {
                val child = node.getChild(i) ?: continue
                queue.add(child to depth + 1)
            }
        }
        return bestDirNode ?: bestAnyNode ?: root
    }

    private fun extractRowsFromContainer(
        container: AccessibilityNodeInfo,
        containerBounds: Rect,
        viewIds: List<String>?,
        stopWhenText: String?,
    ): Pair<List<List<String>>, Boolean> {
        val isWebView = container.className?.toString()?.endsWith("WebView") == true
        val maxChildHeight = (containerBounds.height() * 0.75f).roundToInt().coerceAtLeast(100)

        fun visibleChildrenOf(parent: AccessibilityNodeInfo): List<Pair<AccessibilityNodeInfo, Rect>> {
            val out = mutableListOf<Pair<AccessibilityNodeInfo, Rect>>()
            val r = Rect()
            for (i in 0 until parent.childCount) {
                val child = parent.getChild(i) ?: continue
                if (!child.isVisibleToUser) continue
                child.getBoundsInScreen(r)
                if (r.isEmpty || r.height() < 24 || !Rect.intersects(r, containerBounds)) continue
                out.add(child to Rect(r))
            }
            return out
        }

        var listRoot = container
        if (!isWebView) {
            // Drill through wrapper containers that expose only one visible child
            // (even when hidden/GONE siblings exist, e.g. Settings ScrollView -> RecyclerView).
            var visibleChildren = visibleChildrenOf(listRoot)
            var drill = 0
            while (drill < 10 && visibleChildren.size == 1) {
                listRoot = visibleChildren[0].first
                visibleChildren = visibleChildrenOf(listRoot)
                drill++
            }

            // Expand oversized section wrappers (e.g. a RecyclerView inside a ScrollView
            // alongside a header) into their row children.
            val rowNodes = mutableListOf<Pair<AccessibilityNodeInfo, Rect>>()
            fun expandRows(nodes: List<Pair<AccessibilityNodeInfo, Rect>>, depth: Int) {
                for ((node, bounds) in nodes) {
                    if (depth < 4 && bounds.height() > maxChildHeight) {
                        val sub = visibleChildrenOf(node)
                        if (sub.size >= 2) {
                            expandRows(sub, depth + 1)
                            continue
                        }
                    }
                    rowNodes.add(node to bounds)
                }
            }
            expandRows(visibleChildren, 0)

            val isNativeListClass = listRoot.className?.toString()?.let { cls ->
                cls.endsWith("RecyclerView") || cls.endsWith("ListView") || cls.endsWith("GridView")
            } == true
            val looksLikeItemList = (isNativeListClass && rowNodes.isNotEmpty()) ||
                (rowNodes.size >= 2 && rowNodes.count { (_, r) -> r.height() <= maxChildHeight } >= 2)

            if (looksLikeItemList) {
                val sorted = rowNodes.sortedWith(compareBy({ it.second.top }, { it.second.left }))
                val rows = mutableListOf<List<String>>()
                for ((rowNode, rowBounds) in sorted) {
                    if (stopWhenText != null && subtreeContainsText(rowNode, stopWhenText)) {
                        return rows to true
                    }
                    val cols = extractRowFields(rowNode, viewIds)
                    // When `view_ids` requests structured columns and a row touches the
                    // top clip boundary with its primary column scrolled offscreen, skip
                    // the clipped remnant rather than emitting an empty-key row.
                    val topClippedEmptyPrimary = viewIds != null &&
                        viewIds.size >= 2 &&
                        cols.firstOrNull().isNullOrEmpty() &&
                        rowBounds.top <= containerBounds.top + 12
                    if (cols.isNotEmpty() && !topClippedEmptyPrimary) rows.add(cols)
                }
                return rows to false
            }
        }

        // Fallback for WebView and flat non-list containers: cluster visible leaf
        // text nodes by vertical row bands, skipping the root container itself and
        // oversized non-leaf wrappers (such as a WebView's full-screen document title).
        val flat = mutableListOf<FlatTextEntry>()
        val maxFlatHeight = (containerBounds.height() * 0.5f).roundToInt().coerceAtLeast(120)
        val r = Rect()
        fun collectFlat(node: AccessibilityNodeInfo) {
            if (!node.isVisibleToUser) return
            val vid = node.viewIdResourceName
            val txt = node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }
            val desc = node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() }
            val matchesViewId = viewIds == null || (vid != null && viewIds.any { matchesViewIdSuffix(vid, it) })
            val value = txt ?: if (node.childCount == 0) desc else null
            if (value != null && matchesViewId) {
                node.getBoundsInScreen(r)
                val oversizedWrapper = node.childCount > 0 && r.height() >= maxFlatHeight
                if (!oversizedWrapper && r.height() >= 8 && r.width() > 0 && Rect.intersects(r, containerBounds)) {
                    flat.add(FlatTextEntry(top = r.top, bottom = r.bottom, left = r.left, text = value))
                }
            }
            for (i in 0 until node.childCount) {
                val child = node.getChild(i) ?: continue
                collectFlat(child)
            }
        }
        for (i in 0 until listRoot.childCount) {
            val child = listRoot.getChild(i) ?: continue
            collectFlat(child)
        }
        return clusterFlatNodesIntoRows(flat, stopWhenText)
    }

    private fun matchesViewIdSuffix(fullId: String, wanted: String): Boolean {
        val clean = wanted.removePrefix("#")
        return fullId == clean || fullId.endsWith("/$clean")
    }

    private fun subtreeContainsText(root: AccessibilityNodeInfo, needle: String): Boolean {
        if (!root.isVisibleToUser) return false
        if (root.text?.toString()?.contains(needle, ignoreCase = true) == true) return true
        if (root.contentDescription?.toString()?.contains(needle, ignoreCase = true) == true) return true
        for (i in 0 until root.childCount) {
            val child = root.getChild(i) ?: continue
            if (subtreeContainsText(child, needle)) return true
        }
        return false
    }

    private fun extractRowFields(rowNode: AccessibilityNodeInfo, viewIds: List<String>?): List<String> {
        if (viewIds != null) {
            val byId = HashMap<String, String>()
            fun walk(node: AccessibilityNodeInfo) {
                if (!node.isVisibleToUser) return
                val vid = node.viewIdResourceName
                if (vid != null) {
                    val value = node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }
                        ?: node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() }
                    if (value != null) {
                        for (wanted in viewIds) {
                            if (wanted !in byId && matchesViewIdSuffix(vid, wanted)) {
                                byId[wanted] = value
                            }
                        }
                    }
                }
                for (i in 0 until node.childCount) {
                    val child = node.getChild(i) ?: continue
                    walk(child)
                }
            }
            walk(rowNode)
            if (byId.isEmpty()) return emptyList()
            return viewIds.map { byId[it].orEmpty() }.dropLastWhile { it.isEmpty() }
        }

        val texts = linkedSetOf<String>()
        val fallbackDescs = linkedSetOf<String>()
        fun walk(node: AccessibilityNodeInfo, ancestorDesc: String?) {
            if (!node.isVisibleToUser) return
            val t = node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }
            if (t != null) texts.add(t)
            val d = node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() }
            if (d != null && d != ancestorDesc) fallbackDescs.add(d)
            val nextDesc = d ?: ancestorDesc
            for (i in 0 until node.childCount) {
                val child = node.getChild(i) ?: continue
                walk(child, nextDesc)
            }
        }
        walk(rowNode, null)
        return if (texts.isNotEmpty()) texts.toList() else fallbackDescs.toList()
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

internal data class FlatTextEntry(
    val top: Int,
    val bottom: Int,
    val left: Int,
    val text: String,
)
