package io.github.m4r1vs.heycomputer.ui.haptics

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HapticPatternsTest {

    @Test
    fun allCueAndStyleRecipesAreValid() {
        for (cue in HapticCue.entries) {
            for (style in HapticStyle.entries) {
                val recipe = HapticPatternCatalog.recipeFor(cue, style)
                val label = "$cue/$style"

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

                if (cue == HapticCue.SWITCH_TO_TYPING) {
                    assertTrue("$label should be marked isGesture = true", recipe.isGesture)
                } else {
                    assertFalse("$label should be marked isGesture = false", recipe.isGesture)
                }
            }
        }
    }

    @Test
    fun styleFromIdResolvesKnownStylesAndDefaultsToCrisp() {
        assertEquals(HapticStyle.CRISP, HapticStyle.fromId("crisp"))
        assertEquals(HapticStyle.SWELL, HapticStyle.fromId("swell"))
        assertEquals(HapticStyle.SUBTLE, HapticStyle.fromId("subtle"))
        assertEquals(HapticStyle.CRISP, HapticStyle.fromId(null))
        assertEquals(HapticStyle.CRISP, HapticStyle.fromId(""))
        assertEquals(HapticStyle.CRISP, HapticStyle.fromId("unknown"))
    }
}
