package io.github.m4r1vs.heycomputer.ui.haptics

enum class HapticCue {
    OVERLAY_OPEN,
    SWITCH_TO_TYPING,
    SWIPE_COMMIT,
    PICKER_OPEN,
    PICKER_TICK,
    PICKER_SELECT,
    MESSAGE_SENT,
    MESSAGE_RECEIVED,
    LOCAL_ACTION_DONE,
    QUESTION_ASKED,
    ERROR,

    /** The listening animation takes its next shape. */
    LISTENING_BEAT,

    /** The thinking animation takes its next shape. */
    THINKING_BEAT,

    /** The thinking animation jumps at a new step. */
    THINKING_STEP,

    /** The assistant's tool touches the display. */
    TOOL_TOUCH,

    /** The assistant gives the phone back. */
    PHONE_RETURNED,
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
    /** Goes along with an animation again and again, so any other cue is more important. */
    val isAmbient: Boolean = false,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is HapticRecipe) return false
        return steps == other.steps &&
            fallbackTimingsMs.contentEquals(other.fallbackTimingsMs) &&
            fallbackAmplitudes.contentEquals(other.fallbackAmplitudes) &&
            isGesture == other.isGesture &&
            isAmbient == other.isAmbient
    }

    override fun hashCode(): Int {
        var result = steps.hashCode()
        result = 31 * result + fallbackTimingsMs.contentHashCode()
        result = 31 * result + fallbackAmplitudes.contentHashCode()
        result = 31 * result + isGesture.hashCode()
        result = 31 * result + isAmbient.hashCode()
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

        HapticCue.SWIPE_COMMIT -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.TICK, 0.36f, 0),
            ),
            fallbackTimingsMs = longArrayOf(0, 10),
            fallbackAmplitudes = intArrayOf(0, 92),
            isGesture = true,
        )

        HapticCue.PICKER_OPEN -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.LOW_TICK, 0.24f, 0),
                HapticStep(HapticPrimitive.TICK, 0.40f, 36),
            ),
            fallbackTimingsMs = longArrayOf(0, 10, 36, 12),
            fallbackAmplitudes = intArrayOf(0, 56, 0, 102),
            isGesture = true,
        )

        HapticCue.PICKER_TICK -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.TICK, 0.28f, 0),
            ),
            fallbackTimingsMs = longArrayOf(0, 8),
            fallbackAmplitudes = intArrayOf(0, 68),
            isGesture = true,
        )

        HapticCue.PICKER_SELECT -> HapticRecipe(
            steps = listOf(
                HapticStep(HapticPrimitive.CLICK, 0.40f, 0),
            ),
            fallbackTimingsMs = longArrayOf(0, 12),
            fallbackAmplitudes = intArrayOf(0, 102),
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

        // The weakest: the microphone is open.
        HapticCue.LISTENING_BEAT -> ambient(HapticPrimitive.LOW_TICK, 0.18f, fallbackAmplitude = 36)

        HapticCue.THINKING_BEAT -> ambient(HapticPrimitive.LOW_TICK, 0.24f, fallbackAmplitude = 48)

        HapticCue.THINKING_STEP -> ambient(HapticPrimitive.TICK, 0.30f, fallbackAmplitude = 75)

        HapticCue.TOOL_TOUCH -> ambient(HapticPrimitive.TICK, 0.34f, fallbackAmplitude = 85)

        // The answer comes at about the same time and has a cue of its own, which counts more.
        HapticCue.PHONE_RETURNED -> ambient(HapticPrimitive.LOW_TICK, 0.40f, fallbackAmplitude = 90)
    }

    private fun ambient(primitive: HapticPrimitive, scale: Float, fallbackAmplitude: Int) = HapticRecipe(
        steps = listOf(HapticStep(primitive, scale)),
        fallbackTimingsMs = longArrayOf(0, 10),
        fallbackAmplitudes = intArrayOf(0, fallbackAmplitude),
        isAmbient = true,
    )
}

/** Android ends a vibration when the next one starts, so an ambient one waits until no other plays. */
internal class HapticTurns {
    private var busyUntilMs = Long.MIN_VALUE

    /** Whether [recipe] may play at [nowMs]; if so, it is taken to play from then on. */
    fun take(recipe: HapticRecipe, nowMs: Long): Boolean {
        if (recipe.isAmbient && nowMs < busyUntilMs) return false
        busyUntilMs = nowMs + recipe.fallbackTimingsMs.sum() + MARGIN_MS
        return true
    }

    private companion object {
        /** A primitive can last some 100 ms, longer than what the fallback has for it. */
        const val MARGIN_MS = 200L
    }
}
