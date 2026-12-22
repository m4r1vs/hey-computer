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

enum class HapticStyle(
    val id: String,
    val label: String,
    val subtitle: String,
) {
    CRISP("crisp", "Crisp", "Bright micro-ticks & detents"),
    SWELL("swell", "Swell", "Soft upward blooms & settles"),
    SUBTLE("subtle", "Subtle", "Feather-light minimal taps"),
    ;

    companion object {
        fun fromId(id: String?): HapticStyle =
            entries.firstOrNull { it.id == id } ?: CRISP
    }
}

enum class HapticPrimitive {
    CLICK,
    TICK,
    LOW_TICK,
    QUICK_RISE,
    QUICK_FALL,
    SPIN,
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

object HapticPatternCatalog {
    fun recipeFor(cue: HapticCue, style: HapticStyle): HapticRecipe = when (cue) {
        HapticCue.OVERLAY_OPEN -> when (style) {
            HapticStyle.CRISP -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.28f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.62f, 280),
                ),
                fallbackTimingsMs = longArrayOf(0, 14, 286, 22),
                fallbackAmplitudes = intArrayOf(0, 60, 0, 150),
            )

            HapticStyle.SWELL -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.26f, 0),
                    HapticStep(HapticPrimitive.QUICK_RISE, 0.48f, 280),
                ),
                fallbackTimingsMs = longArrayOf(0, 14, 286, 40),
                fallbackAmplitudes = intArrayOf(0, 55, 0, 130),
            )

            HapticStyle.SUBTLE -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.22f, 0),
                    HapticStep(HapticPrimitive.TICK, 0.44f, 280),
                ),
                fallbackTimingsMs = longArrayOf(0, 12, 288, 18),
                fallbackAmplitudes = intArrayOf(0, 45, 0, 110),
            )
        }

        HapticCue.SWITCH_TO_TYPING -> when (style) {
            HapticStyle.CRISP -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.28f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.62f, 190),
                ),
                fallbackTimingsMs = longArrayOf(0, 14, 196, 22),
                fallbackAmplitudes = intArrayOf(0, 60, 0, 150),
                isGesture = true,
            )

            HapticStyle.SWELL -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.26f, 0),
                    HapticStep(HapticPrimitive.QUICK_RISE, 0.48f, 190),
                ),
                fallbackTimingsMs = longArrayOf(0, 14, 196, 40),
                fallbackAmplitudes = intArrayOf(0, 55, 0, 130),
                isGesture = true,
            )

            HapticStyle.SUBTLE -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.22f, 0),
                    HapticStep(HapticPrimitive.TICK, 0.44f, 190),
                ),
                fallbackTimingsMs = longArrayOf(0, 12, 198, 18),
                fallbackAmplitudes = intArrayOf(0, 45, 0, 110),
                isGesture = true,
            )
        }

        HapticCue.MESSAGE_SENT -> when (style) {
            HapticStyle.CRISP -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.TICK, 0.34f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.54f, 22),
                    HapticStep(HapticPrimitive.TICK, 0.24f, 28),
                ),
                fallbackTimingsMs = longArrayOf(0, 10, 22, 14, 28, 8),
                fallbackAmplitudes = intArrayOf(0, 87, 0, 138, 0, 61),
            )

            HapticStyle.SWELL -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.TICK, 0.32f, 0),
                    HapticStep(HapticPrimitive.QUICK_RISE, 0.32f, 14),
                ),
                fallbackTimingsMs = longArrayOf(0, 10, 14, 28),
                fallbackAmplitudes = intArrayOf(0, 82, 0, 82),
            )

            HapticStyle.SUBTLE -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.CLICK, 0.42f, 0),
                ),
                fallbackTimingsMs = longArrayOf(0, 12),
                fallbackAmplitudes = intArrayOf(0, 107),
            )
        }

        HapticCue.MESSAGE_RECEIVED -> when (style) {
            HapticStyle.CRISP -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.42f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.56f, 42),
                    HapticStep(HapticPrimitive.TICK, 0.28f, 48),
                ),
                fallbackTimingsMs = longArrayOf(0, 12, 42, 16, 48, 8),
                fallbackAmplitudes = intArrayOf(0, 107, 0, 143, 0, 71),
            )

            HapticStyle.SWELL -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.QUICK_FALL, 0.30f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.48f, 18),
                    HapticStep(HapticPrimitive.TICK, 0.26f, 40),
                ),
                fallbackTimingsMs = longArrayOf(0, 26, 18, 14, 40, 8),
                fallbackAmplitudes = intArrayOf(0, 76, 0, 122, 0, 66),
            )

            HapticStyle.SUBTLE -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.LOW_TICK, 0.34f, 0),
                    HapticStep(HapticPrimitive.TICK, 0.36f, 45),
                ),
                fallbackTimingsMs = longArrayOf(0, 10, 45, 8),
                fallbackAmplitudes = intArrayOf(0, 87, 0, 92),
            )
        }

        HapticCue.LOCAL_ACTION_DONE -> when (style) {
            HapticStyle.CRISP -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.CLICK, 0.42f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.62f, 42),
                ),
                fallbackTimingsMs = longArrayOf(0, 14, 42, 16),
                fallbackAmplitudes = intArrayOf(0, 107, 0, 158),
            )

            HapticStyle.SWELL -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.SPIN, 0.30f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.50f, 12),
                ),
                fallbackTimingsMs = longArrayOf(0, 32, 12, 14),
                fallbackAmplitudes = intArrayOf(0, 76, 0, 128),
            )

            HapticStyle.SUBTLE -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.TICK, 0.35f, 0),
                    HapticStep(HapticPrimitive.CLICK, 0.44f, 40),
                ),
                fallbackTimingsMs = longArrayOf(0, 10, 40, 12),
                fallbackAmplitudes = intArrayOf(0, 89, 0, 112),
            )
        }

        HapticCue.QUESTION_ASKED -> when (style) {
            HapticStyle.CRISP -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.TICK, 0.40f, 0),
                    HapticStep(HapticPrimitive.LOW_TICK, 0.36f, 60),
                ),
                fallbackTimingsMs = longArrayOf(0, 10, 60, 12),
                fallbackAmplitudes = intArrayOf(0, 102, 0, 92),
            )

            HapticStyle.SWELL -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.QUICK_RISE, 0.24f, 0),
                    HapticStep(HapticPrimitive.LOW_TICK, 0.34f, 18),
                ),
                fallbackTimingsMs = longArrayOf(0, 26, 18, 12),
                fallbackAmplitudes = intArrayOf(0, 61, 0, 87),
            )

            HapticStyle.SUBTLE -> HapticRecipe(
                steps = listOf(
                    HapticStep(HapticPrimitive.TICK, 0.32f, 0),
                    HapticStep(HapticPrimitive.TICK, 0.28f, 55),
                ),
                fallbackTimingsMs = longArrayOf(0, 8, 55, 8),
                fallbackAmplitudes = intArrayOf(0, 82, 0, 71),
            )
        }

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
