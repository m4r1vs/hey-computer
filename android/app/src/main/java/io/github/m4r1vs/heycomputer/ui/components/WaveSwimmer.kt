package io.github.m4r1vs.heycomputer.ui.components

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.LayoutCoordinates

/**
 * The shape on a [ThinkingWave] as somebody who can also be elsewhere. While it is not [isIn], there is only
 * water, until it gets there or a question needs its body.
 */
@Stable
class WaveSwimmer {
    var isIn by mutableStateOf(true)

    /** The wave that it is in, or on its way to. */
    internal var water by mutableStateOf<Any?>(null)
        private set
    private var place: LayoutCoordinates? = null
    private var onSplash: () -> Unit = {}
    private var last: Offset? = null

    /** Within the wave. */
    internal var at = Offset.Zero

    /** Where the shape is in the root, or was before its wave went away. */
    val center: Offset?
        get() {
            place?.takeIf { it.isAttached }?.let { last = it.localToRoot(at) }
            return last
        }

    fun splash() = onSplash()

    internal fun enter(water: Any, place: LayoutCoordinates, onSplash: () -> Unit) {
        this.place = place
        this.onSplash = onSplash
        this.water = water
    }

    /** Another wave may already have taken its place. */
    internal fun dryUp(water: Any) {
        if (this.water !== water) return
        center
        place = null
        onSplash = {}
        this.water = null
    }
}
