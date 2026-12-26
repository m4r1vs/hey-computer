package io.github.m4r1vs.heycomputer.ui.components

import org.junit.Assert.assertTrue
import org.junit.Test

class TurnLookTest {
    /** Also fails if the app no longer finds `/turn.json`, or a wave parameter in it is missing. */
    @Test
    fun loadsWaveMotionParameters() {
        val wave = TurnLook.shared.wave
        assertTrue(wave.height > 0f)
        assertTrue(wave.radius > 0f)
        assertTrue(wave.crossingMs > 0f)
        assertTrue(wave.shapeMs > 0L)
        assertTrue(wave.jump.stiffness > 0f)
    }
}
