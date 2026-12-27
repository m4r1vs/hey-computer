package io.github.m4r1vs.heycomputer.ui.composer

import kotlin.math.PI
import kotlin.math.hypot
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ComposerShapesTest {
    @Test
    fun theOutlineGoesAroundTheBarOnceWithoutGaps() {
        val bar = BarOutline(400f, 130f, 40f)
        assertEquals(2 * (320f + 50f) + 2 * PI.toFloat() * 40f, bar.length, 0.01f)
        var last = place(bar, 0f)
        assertEquals(400f, last.first, 0.01f)
        assertEquals(90f, last.second, 0.01f)
        for (step in 1..1_000) {
            val next = place(bar, bar.length * step / 1_000)
            val moved = hypot(next.first - last.first, next.second - last.second)
            assertEquals(bar.length / 1_000, moved, 0.02f)
            assertTrue(next.first in -0.01f..400.01f && next.second in -0.01f..130.01f)
            last = next
        }
        assertEquals(400f, last.first, 0.01f)
        assertEquals(90f, last.second, 0.01f)
    }

    @Test
    fun aSoundGetsFurthestOnTheOtherSide() {
        val pill = BarOutline(400f, 80f, 40f)
        assertEquals(0f, pill.fromButton(0f), 0f)
        assertEquals(pill.length / 2, pill.fromButton(pill.length / 2), 0f)
        assertEquals(10f, pill.fromButton(pill.length - 10f), 0.01f)
        val farthest = place(pill, pill.length / 2)
        assertEquals(0f, farthest.first, 0.01f)
        assertEquals(40f, farthest.second, 0.01f)
    }

    @Test
    fun theVoiceRunsAwayFromWhereItIsHeard() {
        val trail = VoiceTrail()
        assertEquals(0f, trail.at(0f), 0f)
        for (ms in 0L..400L step 16) trail.hear(if (ms < 200) 1f else 0f, 1_000 + ms)
        assertTrue(trail.at(210f) > 0.9f)
        assertTrue(trail.at(0f) < 0.3f)
        assertTrue(trail.isSounding)
        for (ms in 416L..3_000L step 16) trail.hear(0f, 1_000 + ms)
        assertFalse(trail.isSounding)
    }

    @Test
    fun aHiddenWindowLeavesNoOldSound() {
        val trail = VoiceTrail()
        for (ms in 0L..400L step 16) trail.hear(1f, ms)
        trail.hear(0f, 60_000)
        assertTrue(trail.at(400f) == 0f)
    }

    private fun place(bar: BarOutline, way: Float): Pair<Float, Float> {
        var place = 0f to 0f
        bar.at(way, 0f) { x, y -> place = x to y }
        return place
    }
}
