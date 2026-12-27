package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MascotPerchTest {
    private val size = 100f

    @Test
    fun isBehindTheEdgeAtFirstAndAboveItInTheEnd() {
        // Its body reaches half its size from the middle at most.
        assertTrue(mascotMiddle(1_000f, size, rise = 0f, sunk = 0f) - size / 2 > 1_000f)
        val up = mascotMiddle(1_000f, size, rise = 1f, sunk = 0f)
        val low = mascotMiddle(1_000f, size, rise = 1f, sunk = 1f)
        assertTrue(up < low)
        assertTrue(low < 1_000f)
    }

    @Test
    fun staysOutOfTheStatusBar() {
        assertTrue(hasRoomAbove(edge = 200f, statusBar = 100f, size = size))
        assertFalse(hasRoomAbove(edge = 150f, statusBar = 100f, size = size))
    }

    @Test
    fun startsInTheMiddleOfTheDropAndEndsAtItsPlace() {
        val ball = Rect(800f, 300f, 900f, 400f)
        val place = Offset(150f, 900f)
        assertEquals(ball.center, inTheDrop(ball, place, size, isMirrored = false, flown = 0f))
        assertEquals(ball.center, inTheDrop(ball, place, size, isMirrored = true, flown = 0f))
        assertEquals(place, inTheDrop(Rect(30f, 930f, 1_000f, 1_100f), place, size, isMirrored = false, flown = 1f))
    }

    @Test
    fun isCarriedByTheDropWhileThatIsStillSmall() {
        val drop = Rect(500f, 400f, 900f, 700f)
        for (flown in listOf(0.1f, 0.3f, 0.5f)) {
            val at = inTheDrop(drop, Offset(-5_000f, 9_000f), size, isMirrored = false, flown)
            assertTrue("$at at $flown", at.x in drop.left..drop.right && at.y in drop.top - size / 2..drop.bottom)
        }
    }

    @Test
    fun followsTheWaveToAndFro() {
        assertEquals(0f, waveAt(0L, startMs = 0L, crossingMs = 2_600f), 0.001f)
        assertEquals(1f, waveAt(1_700L, startMs = 900L, crossingMs = 2_600f), 0.001f)
        assertEquals(0f, waveAt(4_300L, startMs = 900L, crossingMs = 2_600f), 0.001f)
    }
}
