package io.github.m4r1vs.heycomputer.ui.haptics

enum class HapticCue {
    OVERLAY_OPEN,
    SWITCH_TO_TYPING,
    MESSAGE_SENT,
    MESSAGE_RECEIVED,
    LOCAL_ACTION_DONE,
    QUESTION_ASKED,
    ERROR,
}

enum class HapticPrimitive {
    CLICK,
    TICK,
    LOW_TICK,
}

data class HapticStep(
    val primitive: HapticPrimitive,
    val scale: Float,
    val delayMs: Int = 0,
)

data class HapticRecipe(
    val steps: List<HapticStep>,
    val fallbackTimingsMs: LongArray,
    val fallbackAmplitudes: IntArray,
    val isGesture: Boolean = false,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is HapticRecipe) return false
        return steps == other.steps &&
            fallbackTimingsMs.contentEquals(other.fallbackTimingsMs) &&
            fallbackAmplitudes.contentEquals(other.fallbackAmplitudes) &&
            isGesture == other.isGesture
    }

    override fun hashCode(): Int {
        var result = steps.hashCode()
        result = 31 * result + fallbackTimingsMs.contentHashCode()
        result = 31 * result + fallbackAmplitudes.contentHashCode()
        result = 31 * result + isGesture.hashCode()
        return result
    }
}

/** Light taps, felt by the one who holds the phone and hardly heard. */
object HapticPatternCatalog {
    fun recipeFor(cue: HapticCue): HapticRecipe = when (cue) {
        HapticCue.OVERLAY_OPEN -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.LOW_TICK, 0.22f, 0),
                HapticStep(HapticPrimitive.TICK, 0.44f, 280),
            ),
            fallbackTimingsMs = longArrayOf(0, 12, 288, 18),
            fallbackAmplitudes = intArrayOf(0, 45, 0, 110),
        )

        HapticCue.SWITCH_TO_TYPING -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.LOW_TICK, 0.22f, 0),
                HapticStep(HapticPrimitive.TICK, 0.44f, 190),
            ),
            fallbackTimingsMs = longArrayOf(0, 12, 198, 18),
            fallbackAmplitudes = intArrayOf(0, 45, 0, 110),
            isGesture = true,
        )

        HapticCue.MESSAGE_SENT -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.CLICK, 0.42f, 0),
            ),
            fallbackTimingsMs = longArrayOf(0, 12),
            fallbackAmplitudes = intArrayOf(0, 107),
        )

        HapticCue.MESSAGE_RECEIVED -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.LOW_TICK, 0.34f, 0),
                HapticStep(HapticPrimitive.TICK, 0.36f, 45),
            ),
            fallbackTimingsMs = longArrayOf(0, 10, 45, 8),
            fallbackAmplitudes = intArrayOf(0, 87, 0, 92),
        )

        HapticCue.LOCAL_ACTION_DONE -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.TICK, 0.35f, 0),
                HapticStep(HapticPrimitive.CLICK, 0.44f, 40),
            ),
            fallbackTimingsMs = longArrayOf(0, 10, 40, 12),
            fallbackAmplitudes = intArrayOf(0, 89, 0, 112),
        )

        HapticCue.QUESTION_ASKED -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.TICK, 0.32f, 0),
                HapticStep(HapticPrimitive.TICK, 0.28f, 55),
            ),
            fallbackTimingsMs = longArrayOf(0, 8, 55, 8),
            fallbackAmplitudes = intArrayOf(0, 82, 0, 71),
        )

        HapticCue.ERROR -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.LOW_TICK, 0.45f, 0),
                HapticStep(HapticPrimitive.LOW_TICK, 0.32f, 48),
            ),
            fallbackTimingsMs = longArrayOf(0, 16, 48, 14),
            fallbackAmplitudes = intArrayOf(0, 115, 0, 82),
        )
    }
}
