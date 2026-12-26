package io.github.m4r1vs.heycomputer.ui.haptics

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HapticPatternsTest {

    @Test
    fun allRecipesAreValid() {
        val gestureCues = setOf(
            HapticCue.SWITCH_TO_TYPING,
            HapticCue.SWIPE_COMMIT,
            HapticCue.PICKER_OPEN,
            HapticCue.PICKER_TICK,
            HapticCue.PICKER_SELECT,
        )
        for (cue in HapticCue.entries) {
            val recipe = HapticPatternCatalog.recipeFor(cue)
            val label = "$cue"

            assertTrue("$label steps size should be in 1..10", recipe.steps.size in 1..10)
            for ((index, step) in recipe.steps.withIndex()) {
                assertTrue(
                    "$label step[$index] scale ${step.scale} should be in (0, 1]",
                    step.scale > 0f && step.scale <= 1f,
                )
                assertTrue(
                    "$label step[$index] delay ${step.delayMs} should be >= 0",
                    step.delayMs >= 0,
                )
            }

            assertTrue("$label fallbackTimingsMs should be non-empty", recipe.fallbackTimingsMs.isNotEmpty())
            assertEquals(
                "$label fallback arrays must have equal length",
                recipe.fallbackTimingsMs.size,
                recipe.fallbackAmplitudes.size,
            )
            for ((index, timing) in recipe.fallbackTimingsMs.withIndex()) {
                assertTrue("$label fallbackTimingsMs[$index] should be >= 0", timing >= 0L)
            }
            for ((index, amp) in recipe.fallbackAmplitudes.withIndex()) {
                assertTrue(
                    "$label fallbackAmplitudes[$index] ($amp) should be in 0..255",
                    amp in 0..255,
                )
            }

            if (cue in gestureCues) {
                assertTrue("$label should be marked isGesture = true", recipe.isGesture)
            } else {
                assertFalse("$label should be marked isGesture = false", recipe.isGesture)
            }
        }
    }
    @Test
    fun ambientOnesWaitForACueAndNotTheOtherWayRound() {
        val turns = HapticTurns()
        val open = HapticPatternCatalog.recipeFor(HapticCue.OVERLAY_OPEN)
        val sent = HapticPatternCatalog.recipeFor(HapticCue.MESSAGE_SENT)
        val beat = HapticPatternCatalog.recipeFor(HapticCue.LISTENING_BEAT)

        assertTrue(turns.take(open, nowMs = 1_000L))
        // Its second tick comes after 280 ms.
        assertFalse(turns.take(beat, nowMs = 1_300L))
        assertTrue(turns.take(beat, nowMs = 1_650L))
        assertTrue(turns.take(sent, nowMs = 1_651L))
        assertFalse(turns.take(beat, nowMs = 1_652L))
    }

    @Test
    fun onlyWhatGoesAlongWithAnAnimationIsAmbient() {
        val ambient = HapticCue.entries.filter { HapticPatternCatalog.recipeFor(it).isAmbient }
        val expected = listOf(
            HapticCue.LISTENING_BEAT,
            HapticCue.THINKING_BEAT,
            HapticCue.THINKING_STEP,
            HapticCue.TOOL_TOUCH,
            HapticCue.PHONE_RETURNED,
        )
        assertEquals(expected, ambient)
    }
}
