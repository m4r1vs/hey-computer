package io.github.m4r1vs.heycomputer.ui.haptics

import android.content.Context
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.VibratorManager

interface HapticsPlayer {
    fun play(cue: HapticCue)
    fun preview(cue: HapticCue, style: HapticStyle)
}

object NoOpHapticsPlayer : HapticsPlayer {
    override fun play(cue: HapticCue) = Unit
    override fun preview(cue: HapticCue, style: HapticStyle) = Unit
}

class AndroidHapticController(
    context: Context,
    private val isEnabled: () -> Boolean,
    private val currentStyle: () -> HapticStyle,
) : HapticsPlayer {
    private val vibrator = context.applicationContext
        .getSystemService(VibratorManager::class.java)
        ?.defaultVibrator

    override fun play(cue: HapticCue) {
        if (!isEnabled()) return
        playRecipe(cue, currentStyle())
    }

    override fun preview(cue: HapticCue, style: HapticStyle) {
        playRecipe(cue, style)
    }

    private fun playRecipe(cue: HapticCue, style: HapticStyle) {
        val vib = vibrator ?: return
        if (!vib.hasVibrator()) return
        val recipe = HapticPatternCatalog.recipeFor(cue, style)
        val effect = try {
            val primitiveIds = recipe.steps.map { it.primitive.toAndroidId() }.toIntArray()
            if (vib.areAllPrimitivesSupported(*primitiveIds)) {
                val composition = VibrationEffect.startComposition()
                for (step in recipe.steps) {
                    composition.addPrimitive(
                        step.primitive.toAndroidId(),
                        step.scale.coerceIn(0f, 1f),
                        step.delayMs,
                    )
                }
                composition.compose()
            } else if (vib.hasAmplitudeControl()) {
                VibrationEffect.createWaveform(
                    recipe.fallbackTimingsMs,
                    recipe.fallbackAmplitudes,
                    -1,
                )
            } else {
                val predefined = if (cue == HapticCue.ERROR || cue == HapticCue.SWITCH_TO_TYPING) {
                    VibrationEffect.EFFECT_TICK
                } else {
                    VibrationEffect.EFFECT_CLICK
                }
                VibrationEffect.createPredefined(predefined)
            }
        } catch (_: Throwable) {
            return
        }

        // Critical for S24 Ultra silent mode: USAGE_TOUCH / USAGE_GESTURE_INPUT respect Touch Haptics
        // instead of Notification haptics, which are muted when ringerMode is silent.
        val attributes = VibrationAttributes.Builder()
            .setUsage(
                if (recipe.isGesture) {
                    VibrationAttributes.USAGE_GESTURE_INPUT
                } else {
                    VibrationAttributes.USAGE_TOUCH
                },
            )
            .build()

        try {
            vib.vibrate(effect, attributes)
        } catch (_: Throwable) {
            // Best-effort haptics: never crash UI or voice overlay on vendor quirk.
        }
    }

    private fun HapticPrimitive.toAndroidId(): Int = when (this) {
        HapticPrimitive.CLICK -> VibrationEffect.Composition.PRIMITIVE_CLICK
        HapticPrimitive.TICK -> VibrationEffect.Composition.PRIMITIVE_TICK
        HapticPrimitive.LOW_TICK -> VibrationEffect.Composition.PRIMITIVE_LOW_TICK
        HapticPrimitive.QUICK_RISE -> VibrationEffect.Composition.PRIMITIVE_QUICK_RISE
        HapticPrimitive.QUICK_FALL -> VibrationEffect.Composition.PRIMITIVE_QUICK_FALL
        HapticPrimitive.SPIN -> VibrationEffect.Composition.PRIMITIVE_SPIN
    }
}
