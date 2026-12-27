package io.github.m4r1vs.heycomputer.ui.composer

import androidx.graphics.shapes.RoundedPolygon
import androidx.graphics.shapes.star
import kotlin.math.PI
import kotlin.math.abs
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

    @Test
    fun aRectangleIsAsWideAndHighAsItSays() {
        val key = ButtonShape.rectangle(72f, 56f, 16f)
        assertEquals(36f, key.at(0f), 0.01f)
        assertEquals(28f, key.at(0.25f), 0.01f)
        assertEquals(36f, key.at(0.5f), 0.01f)
        val circle = ButtonShape.rectangle(56f, 56f, 28f)
        for (i in 0 until 100) assertEquals(28f, circle.at(i / 100f), 0.01f)
    }

    @Test
    fun aPolygonKeepsItsPoints() {
        val star = ButtonShape.polygon(RoundedPolygon.star(numVerticesPerRadius = 5, innerRadius = 0.5f), 40f)
        val radii = List(360) { star.at(it / 360f) }
        assertEquals(20f, radii.max(), 0.1f)
        assertEquals(10f, radii.min(), 0.3f)
        assertEquals(5, radii.indices.count { radii[it] > 19.9f && radii[it] >= radii[(it + 1) % 360] && radii[it] > radii[(it + 359) % 360] })
    }

    @Test
    fun theButtonCanChangeItsMindWithoutAJump() {
        val star = ButtonShape.polygon(RoundedPolygon.star(numVerticesPerRadius = 5, innerRadius = 0.5f), 40f)
        val key = ButtonShape.rectangle(72f, 56f, 16f)
        val morph = ButtonMorph(key, false)
        assertTrue(morph.lead(star, true, 1f))
        morph.turned = 0.13f
        val seen = List(360) { morph.at(it / 360f, 0.6f) }
        assertTrue(morph.lead(key, false, 0.6f))
        assertTrue(seen.indices.all { abs(seen[it] - morph.at(it / 360f, 0f)) < 0.01f })
        assertFalse(morph.lead(key, false, 0.3f))
        // The clock does not turn what no longer turns.
        val at = morph.at(0.2f, 1f)
        morph.turned = 0.5f
        assertEquals(at, morph.at(0.2f, 1f), 0f)
    }

    private fun place(bar: BarOutline, way: Float): Pair<Float, Float> {
        var place = 0f to 0f
        bar.at(way, 0f) { x, y -> place = x to y }
        return place
    }
}
