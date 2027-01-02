package io.github.m4r1vs.heycomputer.ui.overlay

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MascotLayerTest {
    private val size = 100f

    @Test
    fun startsInTheMiddleOfTheDropAndEndsAtItsPlace() {
        val ball = Rect(800f, 300f, 900f, 400f)
        val place = Offset(150f, 900f)
        assertEquals(ball.center, inTheDrop(ball, place, size, flown = 0f))
        assertEquals(place, inTheDrop(Rect(30f, 930f, 1_000f, 1_100f), place, size, flown = 1f))
    }

    @Test
    fun isCarriedByTheDropWhileThatIsStillSmall() {
        val drop = Rect(500f, 400f, 900f, 700f)
        for (flown in listOf(0.1f, 0.3f, 0.5f, 0.7f)) {
            val at = inTheDrop(drop, Offset(-5_000f, 650f), size, flown)
            assertTrue("$at at $flown", at.x in drop.left + size / 2..drop.right && at.y in drop.top..drop.bottom)
        }
    }
}
