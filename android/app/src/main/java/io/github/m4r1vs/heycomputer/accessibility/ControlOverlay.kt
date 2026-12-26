package io.github.m4r1vs.heycomputer.accessibility

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.annotation.SuppressLint
import android.content.Context
import android.content.res.Configuration
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.Region
import android.os.Build
import android.view.Gravity
import android.view.MotionEvent
import android.view.RoundedCorner
import android.view.SurfaceControl
import android.view.View
import android.view.WindowInsets
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.view.accessibility.AccessibilityEvent
import android.widget.FrameLayout
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.ComposeView
import androidx.core.graphics.toRect
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.savedstate.SavedStateRegistry
import androidx.savedstate.SavedStateRegistryController
import androidx.savedstate.SavedStateRegistryOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner
import io.github.m4r1vs.heycomputer.control.PhoneControlMonitor
import io.github.m4r1vs.heycomputer.ui.haptics.HapticCue
import io.github.m4r1vs.heycomputer.ui.haptics.HapticsPlayer
import io.github.m4r1vs.heycomputer.ui.overlay.ControlPill
import io.github.m4r1vs.heycomputer.ui.overlay.PillMotion
import io.github.m4r1vs.heycomputer.ui.overlay.PillPlace
import io.github.m4r1vs.heycomputer.ui.overlay.ThreadTool
import io.github.m4r1vs.heycomputer.ui.overlay.ToolMotion
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import kotlin.coroutines.resume
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Shows [ControlPill] and [ThreadTool] above everything while the assistant controls the phone. An accessibility service
 * may do that without the permission to draw over other apps.
 *
 * The assistant must not notice it: its screenshots are taken in [whileHidden], its gestures go through it
 * in [lettingThrough], and [Root] keeps its events from the service.
 */
internal class ControlOverlay(
    private val service: AccessibilityService,
    private val monitor: PhoneControlMonitor,
    private val haptics: HapticsPlayer,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val windowManager = service.getSystemService(WindowManager::class.java)
    private var root: Root? = null

    /** A window of its own, because the tool goes everywhere and must never be in the way of a finger. */
    private var toolRoot: Root? = null
    private var owner: Owner? = null

    private var place by mutableStateOf(placeNow())

    /** Where the pill can be touched, in its window. */
    private val pill = RectF()
    private var hiders = 0

    /** Gestures that have to go through the pill, and all that are not over yet. */
    private var passingGestures = 0
    private var runningGestures = 0

    fun start() {
        scope.launch { monitor.control.collect { if (it != null) show() } }
    }

    fun stop() {
        scope.cancel()
        remove()
    }

    private fun show() {
        if (root != null) return
        place = placeNow()
        val owner = Owner().also { owner = it }
        val motion = PillMotion()
        val tool = ToolMotion()
        val view = rootOf(owner) {
            val control by monitor.control.collectAsStateWithLifecycle()
            ControlPill(
                control = control,
                place = place,
                motion = motion,
                toolAt = { tool.at },
                onStop = {
                    monitor.stop()
                    if (runningGestures > 0) liftFinger()
                },
                onPlaced = {
                    pill.set(it.left, it.top, it.right, it.bottom)
                    updateTouchable()
                },
                onReturned = { haptics.play(HapticCue.PHONE_RETURNED) },
                onGone = { if (monitor.control.value == null) remove() },
            )
        }
        val toolView = rootOf(owner) {
            val control by monitor.control.collectAsStateWithLifecycle()
            ThreadTool(control, place, tool, onTouch = { haptics.play(HapticCue.TOOL_TOUCH) })
        }
        root = view
        toolRoot = toolView
        pill.setEmpty()
        // The one that is added later is above.
        windowManager.addView(toolView, toolLayoutParams())
        windowManager.addView(view, layoutParams())
        updateTouchable()
    }

    private fun rootOf(owner: Owner, content: @Composable () -> Unit): Root {
        val view = Root(service) { place = placeNow() }
        view.setViewTreeLifecycleOwner(owner)
        view.setViewTreeSavedStateRegistryOwner(owner)
        view.addView(ComposeView(service).apply { setContent { HeyComputerTheme(content = content) } })
        view.visibilityOfContent(hiders == 0)
        return view
    }

    private fun remove() {
        listOfNotNull(root, toolRoot).forEach(windowManager::removeViewImmediate)
        owner?.destroy()
        root = null
        toolRoot = null
        owner = null
    }

    private fun toolLayoutParams() = layoutParams().apply {
        height = LayoutParams.MATCH_PARENT
        flags = flags or LayoutParams.FLAG_NOT_TOUCHABLE
        title = "Hey Computer tool"
    }

    /** At the very top, because the thread comes out of the camera, and as wide as the display. */
    private fun layoutParams(): LayoutParams {
        // Only from Android 14 on can touches beside the pill reach what is below.
        val touch = if (Build.VERSION.SDK_INT >= TOUCHABLE_SINCE) 0 else LayoutParams.FLAG_NOT_TOUCHABLE
        return LayoutParams(
            LayoutParams.MATCH_PARENT,
            LayoutParams.WRAP_CONTENT,
            LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                LayoutParams.FLAG_LAYOUT_NO_LIMITS or LayoutParams.FLAG_HARDWARE_ACCELERATED or
                LayoutParams.FLAG_KEEP_SCREEN_ON or touch,
            PixelFormat.TRANSLUCENT,
        ).apply {
            title = "Hey Computer control"
            gravity = Gravity.TOP or Gravity.CENTER_HORIZONTAL
            layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            fitInsetsTypes = 0
        }
    }

    private fun placeNow(): PillPlace {
        val metrics = windowManager.currentWindowMetrics
        val insets = metrics.windowInsets
        val density = service.resources.displayMetrics.density
        val bars = insets.getInsetsIgnoringVisibility(
            WindowInsets.Type.statusBars() or WindowInsets.Type.displayCutout(),
        ).top
        val cutout = RectF()
        insets.displayCutout?.cutoutPath?.computeBounds(cutout, true)
        // Some devices report the hole together with all that is between it and the edge.
        val radius = minOf(cutout.width(), cutout.height()) / 2
        val isHole = radius > 0 && cutout.width() < 1.8f * cutout.height() && cutout.bottom < 80 * density
        return PillPlace(
            width = metrics.bounds.width().toFloat(),
            displayHeight = metrics.bounds.height().toFloat(),
            barsBottom = bars.toFloat(),
            hole = if (isHole) Rect(Offset(cutout.centerX(), cutout.bottom - radius), radius) else null,
            corner = insets.getRoundedCorner(RoundedCorner.POSITION_TOP_LEFT)?.radius?.toFloat() ?: (28 * density),
            density = density,
        )
    }

    private fun updateTouchable() {
        if (Build.VERSION.SDK_INT < TOUCHABLE_SINCE) return
        val region = if (passingGestures > 0 || pill.isEmpty) Region() else Region(pill.toRect())
        root?.rootSurfaceControl?.setTouchableRegion(region)
    }

    /** Runs [capture] without the pill on the display. */
    suspend fun <T> whileHidden(capture: suspend () -> T): T {
        withContext(Dispatchers.Main.immediate) {
            hiders++
            val roots = listOfNotNull(root, toolRoot)
            roots.forEach { it.visibilityOfContent(false) }
            coroutineScope { roots.forEach { launch { it.awaitOnDisplay() } } }
        }
        try {
            return capture()
        } finally {
            withContext(NonCancellable + Dispatchers.Main.immediate) {
                if (--hiders == 0) listOfNotNull(root, toolRoot).forEach { it.visibilityOfContent(true) }
            }
        }
    }

    /** Runs [gesture] so that it reaches what is below the pill, if it goes there: [area] is in pixels of the display. */
    suspend fun <T> lettingThrough(area: RectF, gesture: suspend () -> T): T = withContext(Dispatchers.Main.immediate) {
        var isPassing = isInTheWay(area)
        fun endPassing() {
            if (!isPassing) return
            isPassing = false
            passingGestures--
            updateTouchable()
        }

        var ending: Job? = null
        if (isPassing) passingGestures++
        runningGestures++
        try {
            if (isPassing) {
                updateTouchable()
                root?.invalidate()
                // The input dispatcher hears of it some frames later, and nothing tells when.
                delay(LET_THROUGH_MS)
                // Once the finger is down, it stays with the window it is on. The pill can be touched again
                // then, so that a long gesture can be stopped.
                ending = scope.launch {
                    delay(LET_THROUGH_MS)
                    endPassing()
                }
            }
            gesture()
        } finally {
            runningGestures--
            ending?.cancel()
            endPassing()
        }
    }

    private fun isInTheWay(area: RectF): Boolean {
        val view = root ?: return false
        val at = IntArray(2).also(view::getLocationOnScreen)
        val onDisplay = RectF(pill).apply { offset(at[0].toFloat(), at[1].toFloat()) }
        // A tap has an area of 0, which RectF.intersects takes for none.
        return area.left <= onDisplay.right && area.right >= onDisplay.left &&
            area.top <= onDisplay.bottom && area.bottom >= onDisplay.top
    }

    /** Android cancels a gesture when the next one begins. This one touches only the pill, where [Root] ignores it. */
    private fun liftFinger() {
        val path = Path().apply { moveTo(pill.centerX(), pill.centerY()) }
        service.dispatchGesture(
            GestureDescription.Builder().addStroke(GestureDescription.StrokeDescription(path, 0, 1)).build(),
            null,
            null,
        )
    }

    /** Waits until what was changed in this view before is what the display shows. */
    private suspend fun View.awaitOnDisplay() {
        withTimeoutOrNull(HIDE_TIMEOUT_MS) {
            suspendCancellableCoroutine { continuation ->
                val shown = SurfaceControl.Transaction().addTransactionCommittedListener(service.mainExecutor) {
                    if (continuation.isActive) continuation.resume(Unit)
                }
                if (rootSurfaceControl?.applyTransactionOnDraw(shown) == true) {
                    invalidate()
                } else {
                    continuation.resume(Unit)
                }
            }
        }
    }

    private fun Root.visibilityOfContent(isVisible: Boolean) {
        getChildAt(0).visibility = if (isVisible) View.VISIBLE else View.INVISIBLE
    }

    @SuppressLint("ViewConstructor")
    private class Root(context: Context, private val onTurned: () -> Unit) : FrameLayout(context) {
        /** The assistant's own gesture came too early. It must never press the button that stops it. */
        override fun dispatchTouchEvent(event: MotionEvent): Boolean =
            if (event.flags and FLAG_IS_ACCESSIBILITY_EVENT != 0) false else super.dispatchTouchEvent(event)

        // The service would take this app for the one in front, and each new word for a change of the screen.
        override fun sendAccessibilityEvent(eventType: Int) = Unit

        override fun sendAccessibilityEventUnchecked(event: AccessibilityEvent) = Unit

        override fun requestSendAccessibilityEvent(child: View, event: AccessibilityEvent): Boolean = false

        override fun onConfigurationChanged(newConfig: Configuration) {
            super.onConfigurationChanged(newConfig)
            onTurned()
        }
    }

    private class Owner : SavedStateRegistryOwner {
        private val registry = LifecycleRegistry(this)
        private val saved = SavedStateRegistryController.create(this)
        override val lifecycle: Lifecycle get() = registry
        override val savedStateRegistry: SavedStateRegistry get() = saved.savedStateRegistry

        init {
            saved.performRestore(null)
            registry.currentState = Lifecycle.State.RESUMED
        }

        fun destroy() {
            registry.currentState = Lifecycle.State.DESTROYED
        }
    }

    private companion object {
        const val TOUCHABLE_SINCE = Build.VERSION_CODES.UPSIDE_DOWN_CAKE

        /** Hidden in [MotionEvent]: a gesture that an accessibility service made. */
        const val FLAG_IS_ACCESSIBILITY_EVENT = 0x800
        const val HIDE_TIMEOUT_MS = 250L
        const val LET_THROUGH_MS = 150L
    }
}
