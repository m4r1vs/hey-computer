package io.github.m4r1vs.heycomputer.ui.components

import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class QuestionOutlineTest {
    private val lobes = Lobes()

    @Test
    fun `each shape ends where the next one starts`() {
        for (shape in 0 until 14) for (i in 0 until 90) {
            val part = i / 90f
            assertEquals(lobes.at(shape, 1f)(part), lobes.at(shape + 1, 0f)(part), 1e-4f)
        }
    }

    @Test
    fun `the outline has no gap where the turn is complete, whichever way it rolled`() {
        for (shape in 0 until 7) {
            val at = lobes.at(shape, 0.5f)
            assertEquals(at(0f), at(0.99999f), 0.01f)
            assertEquals(at(0.25f), at(-3.75f), 1e-3f)
        }
    }

    @Test
    fun `a bump never reaches as far as the shape is wide`() {
        for (shape in 0 until 7) for (i in 0 until 360) assertTrue(abs(lobes.at(shape, 0f)(i / 360f)) < 0.6f)
    }
}
