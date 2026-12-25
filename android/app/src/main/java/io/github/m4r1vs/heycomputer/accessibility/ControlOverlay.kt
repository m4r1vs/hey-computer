package io.github.m4r1vs.heycomputer.accessibility

import android.accessibilityservice.AccessibilityService
import android.annotation.SuppressLint
import android.content.Context
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.Region
import android.os.Build
import android.view.Gravity
import android.view.MotionEvent
import android.view.SurfaceControl
import android.view.View
import android.view.WindowInsets
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.view.accessibility.AccessibilityEvent
import android.widget.FrameLayout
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
import io.github.m4r1vs.heycomputer.ui.overlay.ControlPill
import io.github.m4r1vs.heycomputer.ui.overlay.PillPlace
import io.github.m4r1vs.heycomputer.ui.theme.HeyComputerTheme
import kotlin.coroutines.resume
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Shows [ControlPill] above everything while the assistant controls the phone. An accessibility service
 * may do that without the permission to draw over other apps.
 *
 * The assistant must not notice it: its screenshots are taken in [whileHidden], its gestures go through it
 * in [lettingThrough], and [Root] keeps its events from the service.
 */
internal class ControlOverlay(
    private val service: AccessibilityService,
    private val monitor: PhoneControlMonitor,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val windowManager = service.getSystemService(WindowManager::class.java)
    private var root: Root? = null
    private var owner: Owner? = null

    private var place by mutableStateOf(placeNow())

    /** Where the pill can be touched, in its window. */
    private val pill = RectF()
    private var hiders = 0
    private var gestures = 0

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
        val view = Root(service) { place = placeNow() }
        view.setViewTreeLifecycleOwner(owner)
        view.setViewTreeSavedStateRegistryOwner(owner)
        view.addView(
            ComposeView(service).apply {
                setContent {
                    val control by monitor.control.collectAsStateWithLifecycle()
                    HeyComputerTheme {
                        ControlPill(
                            control = control,
                            place = place,
                            onStop = monitor::stop,
                            onPlaced = {
                                pill.set(it.left, it.top, it.right, it.bottom)
                                updateTouchable()
                            },
                            onGone = { if (monitor.control.value == null) remove() },
                        )
                    }
                }
            },
        )
        root = view
        pill.setEmpty()
        view.visibilityOfContent(hiders == 0)
        windowManager.addView(view, layoutParams())
        updateTouchable()
    }

    private fun remove() {
        root?.let(windowManager::removeViewImmediate)
        owner?.destroy()
        root = null
        owner = null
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
                LayoutParams.FLAG_LAYOUT_NO_LIMITS or LayoutParams.FLAG_HARDWARE_ACCELERATED or touch,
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
            barsBottom = bars.toFloat(),
            hole = if (isHole) Rect(Offset(cutout.centerX(), cutout.bottom - radius), radius) else null,
            density = density,
        )
    }

    private fun updateTouchable() {
        if (Build.VERSION.SDK_INT < TOUCHABLE_SINCE) return
        val region = if (gestures > 0 || pill.isEmpty) Region() else Region(pill.toRect())
        root?.rootSurfaceControl?.setTouchableRegion(region)
    }

    /** Runs [capture] without the pill on the display. */
    suspend fun <T> whileHidden(capture: suspend () -> T): T {
        withContext(Dispatchers.Main.immediate) {
            hiders++
            root?.let {
                it.visibilityOfContent(false)
                it.awaitOnDisplay()
            }
        }
        try {
            return capture()
        } finally {
            withContext(NonCancellable + Dispatchers.Main.immediate) {
                if (--hiders == 0) root?.visibilityOfContent(true)
            }
        }
    }

    /** Runs [gesture] so that it reaches what is below the pill, if it goes there: [area] is in pixels of the display. */
    suspend fun <T> lettingThrough(area: RectF, gesture: suspend () -> T): T {
        val isInTheWay = withContext(Dispatchers.Main.immediate) {
            val view = root ?: return@withContext false
            val at = IntArray(2).also(view::getLocationOnScreen)
            val onDisplay = RectF(pill).apply { offset(at[0].toFloat(), at[1].toFloat()) }
            // A tap has an area of 0, which RectF.intersects takes for none.
            val touched = area.left <= onDisplay.right && area.right >= onDisplay.left &&
                area.top <= onDisplay.bottom && area.bottom >= onDisplay.top
            if (touched) {
                gestures++
                updateTouchable()
                view.invalidate()
            }
            touched
        }
        if (!isInTheWay) return gesture()
        try {
            // The input dispatcher hears of it some frames later, and nothing tells when.
            delay(LET_THROUGH_MS)
            return gesture()
        } finally {
            withContext(NonCancellable + Dispatchers.Main.immediate) {
                gestures--
                updateTouchable()
            }
        }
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
